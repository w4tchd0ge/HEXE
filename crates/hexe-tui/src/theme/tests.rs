//! Theme tests: every token at every depth, the §4 contrast targets, the
//! `theme.toml` layering and the state styles of §5.

use std::path::Path;

use ratatui::style::{Color, Modifier, Style};

use super::color::{contrast, xterm_rgb, Ansi, Rgb};
use super::file::ThemeOverrides;
use super::palette::Variant;
use super::*;

const VARIANTS: [Variant; 2] = [Variant::Dark, Variant::Light];
const DEPTHS: [Depth; 4] = [Depth::TrueColor, Depth::C256, Depth::C16, Depth::None];

fn overrides(text: &str) -> ThemeOverrides {
    match file::parse(Path::new("theme.toml"), text) {
        Ok((o, _)) => o,
        Err(e) => panic!("{e}"),
    }
}

fn resolved(v: Variant, text: &str) -> Resolved {
    Resolved::new(v, &overrides(text)).0
}

/// Every colour a theme exposes, for "has a value" checks.
fn all_colors(t: &Theme) -> Vec<Color> {
    let mut v = vec![
        t.bg,
        t.surface,
        t.surface_raised,
        t.border,
        t.border_focus,
        t.text,
        t.text_muted,
        t.accent,
        t.danger,
        t.warn,
        t.ok,
        t.selection,
        t.text_disabled,
        t.accent_fg,
        t.key,
        t.info,
        t.selection_fg,
        t.match_bg,
        t.match_fg,
        t.insertion,
        t.insertion_fg,
        t.control,
        t.escape,
        t.diff_add,
        t.diff_remove,
        t.diff_change,
    ];
    v.extend(t.highlights);
    v
}

#[test]
fn every_token_has_a_value_in_every_palette_at_every_depth() {
    for v in PaletteId::ALL {
        let r = Resolved::new(v, &ThemeOverrides::default()).0;
        for tok in Tok::ALL {
            let tc = r.get(*tok);
            assert_eq!(color_at(tc, Depth::TrueColor), tc.hex.color());
            assert_eq!(color_at(tc, Depth::C256), Color::Indexed(tc.c256));
            assert_eq!(color_at(tc, Depth::None), Color::Reset);
            // Only the reverse-video tokens lack a 16-colour value.
            let reverse = matches!(
                tok,
                Tok::AccentFg
                    | Tok::Selection
                    | Tok::SelectionFg
                    | Tok::Insertion
                    | Tok::InsertionFg
            );
            assert_eq!(tc.c16 == Ansi::Reverse, reverse, "{v:?} {}", tok.name());
        }
        for d in DEPTHS {
            let t = r.at(d);
            for c in all_colors(&t) {
                match d {
                    Depth::TrueColor => assert!(matches!(c, Color::Rgb(..)), "{c:?}"),
                    Depth::C256 => assert!(matches!(c, Color::Indexed(_)), "{c:?}"),
                    Depth::C16 => assert!(!matches!(c, Color::Rgb(..) | Color::Indexed(_))),
                    Depth::None => assert_eq!(c, Color::Reset),
                }
            }
            for s in Syn::ALL {
                assert!(t.syntax.get(*s).fg.is_some(), "{v:?} {d:?} {}", s.name());
            }
            for s in Sev::ALL {
                assert!(t.severity.get(*s).fg.is_some(), "{}", s.name());
            }
        }
    }
}

#[test]
fn built_in_values_follow_the_spec_tables() {
    let dark = Theme::dark();
    assert_eq!(dark.text_muted, Color::Rgb(0x8f, 0x96, 0xa3));
    assert_eq!(dark.danger, Color::Rgb(0xf4, 0x70, 0x67));
    assert_eq!(dark.selection, Color::Rgb(0x33, 0x41, 0x5a));
    let light = Theme::light();
    assert_eq!(light.control, Color::Rgb(0x86, 0x8d, 0x98));
    assert_eq!(light.accent_fg, Color::Rgb(0xff, 0xff, 0xff));
    // role::* now come from the palette: light syntax uses light roles.
    assert_eq!(
        light.syntax.get(Syn::HttpHeaderName).fg,
        Some(Color::Rgb(0x0b, 0x5c, 0xad))
    );
    assert_eq!(
        light.syntax.get(Syn::JsonString).fg,
        Some(Color::Rgb(0x17, 0x70, 0x2f))
    );
    assert_eq!(light.syntax.get(Syn::Control).fg, Some(light.control));
    let d16 = Theme::builtin(Variant::Dark, Depth::C16);
    assert_eq!(d16.accent, Color::LightCyan);
    assert_eq!(d16.border, Color::DarkGray);
    assert_eq!(
        Theme::builtin(Variant::Light, Depth::C16).accent,
        Color::Magenta
    );
    assert_eq!(
        Theme::builtin(Variant::Dark, Depth::C256).accent,
        Color::Indexed(209)
    );
    // Highlights are tokens, not literals: magenta is the new #d787d7.
    assert_eq!(
        dark.highlight(Highlight::Magenta),
        Color::Rgb(0xd7, 0x87, 0xd7)
    );
    assert_eq!(
        light.highlight(Highlight::Yellow),
        Color::Rgb(0x8a, 0x67, 0x00)
    );
    assert_eq!(dark.highlight(Highlight::Gray), dark.text_muted);
}

/// theme.md §4: truecolor targets exactly, 256 colours within 0.5, for
/// every built-in palette with its own table (WP-01, A-536).
#[test]
fn contrast_targets_hold_for_the_built_in_palettes() {
    let mut failures = Vec::new();
    for v in PaletteId::ALL {
        let r = Resolved::new(v, &ThemeOverrides::default()).0;
        for check in contrast_checks_for(v) {
            let (fg, bg) = (r.get(check.fg), r.get(check.bg));
            for (depth, a, b, tol) in [
                ("truecolor", fg.hex, bg.hex, 0.0),
                ("256", xterm_rgb(fg.c256), xterm_rgb(bg.c256), 0.5),
            ] {
                let ratio = contrast(a, b);
                if ratio + tol + 1e-9 < check.min || ratio > check.max + tol + 1e-9 {
                    failures.push(format!(
                        "{v:?} {depth}: {} on {} = {ratio:.2} ({}..{})",
                        check.fg.name(),
                        check.bg.name(),
                        check.min,
                        check.max
                    ));
                }
            }
        }
        assert!(r.contrast_issues().is_empty(), "{:?}", r.contrast_issues());
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn measured_values_quoted_in_the_spec() {
    let ratio = |v, a: Tok, b: Tok| {
        let r = resolved(v, "");
        contrast(r.get(a).hex, r.get(b).hex)
    };
    let near = |x: f64, want: f64| (x - want).abs() < 0.06;
    assert!(near(ratio(Variant::Dark, Tok::Text, Tok::Bg), 12.9));
    assert!(near(ratio(Variant::Dark, Tok::TextMuted, Tok::Bg), 6.0));
    assert!(near(ratio(Variant::Light, Tok::Text, Tok::Bg), 15.3));
    // 6.1 with ember; 7.9 with the plum accent (2026-11-28).
    assert!(near(
        ratio(Variant::Light, Tok::AccentFg, Tok::Accent),
        7.87
    ));
    assert!(ratio(Variant::Light, Tok::Control, Tok::Bg) >= 3.2);
}

#[test]
fn a_bad_user_theme_gets_contrast_warnings() {
    let inputs = ThemeInputs {
        choice: ThemeChoice::Palette(PaletteId::Graphite),
        overrides: overrides("[ui]\ntext = \"#333333\"\n"),
        ..ThemeInputs::default()
    };
    let (_, warnings) = inputs.build();
    assert!(
        warnings
            .iter()
            .any(|w| w.starts_with("text on bg has contrast")),
        "{warnings:?}"
    );
    // Built-ins alone never warn.
    let (_, none) = ThemeInputs::default().build();
    assert!(none.is_empty(), "{none:?}");
}

#[test]
fn inherits_only_equals_the_built_in_theme() {
    let named = PaletteId::ALL.map(|p| (p.name(), p)).into_iter().chain([
        ("dark", PaletteId::Graphite),
        ("light", PaletteId::GraphiteLight),
    ]);
    for (name, p) in named {
        let o = overrides(&format!("inherits = \"{name}\"\n"));
        let r = Resolved::new(p, &o).0;
        assert_eq!(r, Resolved::new(p, &ThemeOverrides::default()).0);
        for d in DEPTHS {
            assert_eq!(r.at(d), Theme::builtin(p, d));
        }
        // Through the inputs, `inherits` picks the palette.
        let inputs = ThemeInputs {
            overrides: o,
            color: ColorSetting::Fixed(Depth::TrueColor),
            ..ThemeInputs::default()
        };
        assert_eq!(
            inputs.build().0,
            Theme::builtin(p, Depth::TrueColor),
            "{name}"
        );
    }
    let inputs = ThemeInputs {
        choice: ThemeChoice::Palette(PaletteId::Graphite),
        overrides: overrides("inherits = \"light\"\n"),
        color: ColorSetting::Fixed(Depth::TrueColor),
        ..ThemeInputs::default()
    };
    assert_eq!(inputs.build().0, Theme::light());
}

#[test]
fn palette_overrides_retarget_every_token_using_the_name() {
    let r = resolved(Variant::Dark, "[palette]\norange = \"#00ff00\"\n");
    for t in [Tok::Accent, Tok::BorderFocus] {
        let tc = r.get(t);
        assert_eq!(tc.hex, Rgb(0, 255, 0));
        assert_eq!(tc.c256, 46, "nearest xterm index computed");
        assert_eq!(tc.c16, Ansi::BrightCyan, "c16 inherited");
    }
    let r = resolved(
        Variant::Dark,
        "[palette]\nink = { hex = \"#000000\", c256 = 16 }\n[ui]\nbg = \"ink\"\n",
    );
    assert_eq!(r.get(Tok::Bg).hex, Rgb(0, 0, 0));
    assert_eq!(r.get(Tok::Bg).c256, 16);
}

#[test]
fn token_overrides_and_references() {
    let r = resolved(
        Variant::Dark,
        "[ui]\naccent = \"#123456\"\nwarn = \"accent\"\ndanger = { c256 = 196, c16 = \"red\" }\n",
    );
    assert_eq!(r.get(Tok::Accent).hex, Rgb(0x12, 0x34, 0x56));
    // A reference sees the overridden value.
    assert_eq!(r.get(Tok::Warn), r.get(Tok::Accent));
    let danger = r.get(Tok::Danger);
    assert_eq!(danger.hex, Rgb(0xf4, 0x70, 0x67));
    assert_eq!((danger.c256, danger.c16), (196, Ansi::Red));
    // `escape` follows `warn` by default only through the palette, so an
    // override of `warn` alone leaves it (it is its own token).
    assert_eq!(r.get(Tok::Escape).hex, Rgb(0xe8, 0xb3, 0x39));
}

#[test]
fn role_and_syntax_overrides_cascade_and_toggle_modifiers() {
    let o = "[syntax]\n\"role.name\" = \"#ff0000\"\n\"json.key\" = { hex = \"#00ff00\", italic = true }\n\"http.method\" = { bold = false }\n[severity]\nhigh = { color = \"info\", underline = true }\n";
    let t = resolved(Variant::Dark, o).at(Depth::TrueColor);
    // Every token with role `name` follows the role…
    assert_eq!(
        t.syntax.get(Syn::HttpHeaderName).fg,
        Some(Color::Rgb(255, 0, 0))
    );
    assert_eq!(t.syntax.get(Syn::FormName).fg, Some(Color::Rgb(255, 0, 0)));
    // …unless the token itself is overridden.
    let key = t.syntax.get(Syn::JsonKey);
    assert_eq!(key.fg, Some(Color::Rgb(0, 255, 0)));
    assert!(key.add_modifier.contains(Modifier::ITALIC));
    let method = t.syntax.get(Syn::HttpMethod);
    assert!(!method.add_modifier.contains(Modifier::BOLD));
    assert_eq!(method.fg, Theme::dark().syntax.get(Syn::HttpMethod).fg);
    let high = t.severity.get(Sev::High);
    assert_eq!(high.fg, Some(t.info));
    assert!(high
        .add_modifier
        .contains(Modifier::BOLD | Modifier::UNDERLINED));
}

#[test]
fn highlight_overrides() {
    let t = resolved(Variant::Light, "[highlight]\npink = \"#ff00ff\"\n").at(Depth::TrueColor);
    assert_eq!(t.highlight(Highlight::Pink), Color::Rgb(255, 0, 255));
    assert_eq!(t.highlight(Highlight::Red), t.danger);
}

#[test]
fn inputs_pick_depth_variant_and_probe_needs() {
    let mut i = ThemeInputs {
        env: TermEnv {
            colorterm: Some("truecolor".into()),
            ..TermEnv::default()
        },
        ..ThemeInputs::default()
    };
    assert!(i.needs_background());
    assert_eq!(i.build().0, Theme::dark());
    i.background = Some(Rgb(250, 250, 250));
    assert_eq!(i.build().0, Theme::light());
    // ansi: the 16-colour column of the probed variant.
    i.choice = ThemeChoice::Ansi;
    assert_eq!(i.depth(), Depth::C16);
    assert_eq!(i.build().0, Theme::builtin(Variant::Light, Depth::C16));
    // Fixed themes and no-colour mode need no probe.
    i.choice = ThemeChoice::Palette(PaletteId::Graphite);
    assert!(!i.needs_background());
    i.choice = ThemeChoice::Auto;
    i.env.no_color = true;
    assert!(!i.needs_background());
    assert_eq!(i.build().0.depth(), Depth::None);
    // ansi never raises the depth.
    i.choice = ThemeChoice::Ansi;
    assert_eq!(i.depth(), Depth::None);
}

#[test]
fn state_styles_degrade_to_modifiers_without_colour() {
    let none = Theme::builtin(Variant::Dark, Depth::None);
    let rev = Modifier::REVERSED;
    assert!(none.selected().add_modifier.contains(rev));
    assert!(none
        .active_tab()
        .add_modifier
        .contains(rev | Modifier::BOLD));
    assert!(none
        .active_subtab()
        .add_modifier
        .contains(Modifier::BOLD | Modifier::UNDERLINED));
    assert!(none.on_selection(Style::new()).add_modifier.contains(rev));
    assert!(none
        .search_hit(Style::new())
        .add_modifier
        .contains(Modifier::UNDERLINED | Modifier::BOLD));
    assert!(none
        .insertion_mark(Style::new())
        .add_modifier
        .contains(rev | Modifier::UNDERLINED));
    assert!(none.button(true, true).add_modifier.contains(rev));
    assert!(none.key_label().add_modifier.contains(Modifier::BOLD));
    // A selected row in reverse video drops per-cell colours.
    let base = none.selected();
    assert_eq!(none.tint(base, none.ok, true), base);

    let c16 = Theme::builtin(Variant::Dark, Depth::C16);
    assert!(c16.selected().add_modifier.contains(rev));
    let hit = c16.search_hit(Style::new());
    assert_eq!((hit.fg, hit.bg), (Some(Color::Black), Some(Color::Yellow)));
    // WP-01: insertion is reverse video in 16 colours (was magenta).
    let ins = c16.insertion_mark(Style::new());
    assert_eq!((ins.fg, ins.bg), (None, None));
    assert!(ins.add_modifier.contains(rev | Modifier::UNDERLINED));

    let tc = Theme::dark();
    assert_eq!(tc.selected().bg, Some(tc.selection));
    assert!(!tc.selected().add_modifier.contains(rev));
    let tab = tc.active_tab();
    assert_eq!((tab.fg, tab.bg), (Some(tc.accent_fg), Some(tc.accent)));
    let danger = tc.button(true, true);
    assert_eq!((danger.fg, danger.bg), (Some(tc.bg), Some(tc.danger)));
    let ok = tc.button(false, true);
    assert_eq!((ok.fg, ok.bg), (Some(tc.accent_fg), Some(tc.accent)));
    assert_eq!(tc.tint(Style::new(), tc.ok, true).fg, Some(tc.ok));
}

/// H3 UX #1: a modified difference is underlined at every depth and a
/// one-sided one never is (unless current), so shape tells them apart
/// without relying on hue.
#[test]
fn modified_differences_are_underlined_at_every_depth() {
    use hexe_core::compare::ChangeKind;
    for v in VARIANTS {
        for d in DEPTHS {
            let t = Theme::builtin(v, d);
            let under = |k| {
                t.diff_mark(k, false, Style::new())
                    .add_modifier
                    .contains(Modifier::UNDERLINED)
            };
            assert!(under(ChangeKind::Modified), "{v:?} {d:?}");
            assert!(!under(ChangeKind::Removed), "{v:?} {d:?}");
            assert!(!under(ChangeKind::Added), "{v:?} {d:?}");
        }
    }
}
