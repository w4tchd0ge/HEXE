//! WP-01 tests: the role helpers at every depth (`http_status`,
//! `http_method`, `severity`, `scope`, `diff`, `chip`, `backdrop`), the
//! 16-colour distinctness of the state colours, `insertion` never being a
//! foreground, no colour and no DIM without colour, and `[ui] theme`
//! reloading the new palettes.

use std::sync::Arc;

use hexe_core::compare::ChangeKind;
use hexe_core::findings::Severity;
use ratatui::style::{Color, Modifier, Style};

use super::*;

const DEPTHS: [Depth; 4] = [Depth::TrueColor, Depth::C256, Depth::C16, Depth::None];

/// Every built-in palette at every depth.
fn every_theme() -> impl Iterator<Item = Theme> {
    PaletteId::ALL
        .into_iter()
        .flat_map(|p| DEPTHS.map(|d| Theme::builtin(p, d)))
}

/// True when `st` carries no colour at all (fg/bg unset or the default).
fn colourless(st: Style) -> bool {
    matches!(st.fg, None | Some(Color::Reset)) && matches!(st.bg, None | Some(Color::Reset))
}

/// Every style the role helpers produce on `t`.
fn helper_styles(t: &Theme) -> Vec<Style> {
    let mut v = Vec::new();
    for code in [
        None,
        Some(101),
        Some(200),
        Some(302),
        Some(404),
        Some(503),
        Some(42),
    ] {
        v.push(t.http_status(code));
    }
    for m in [&b"GET"[..], b"POST", b"DELETE", b"TRACE"] {
        v.push(t.http_method(m));
    }
    v.extend(Severity::ALL.map(|s| t.severity(s)));
    for s in [
        ScopeRole::In,
        ScopeRole::Partly,
        ScopeRole::Out,
        ScopeRole::Excluded,
    ] {
        v.push(t.scope(s));
    }
    for k in [ChangeKind::Added, ChangeKind::Removed, ChangeKind::Modified] {
        v.push(t.diff(k));
        v.push(t.diff_mark(k, true, Style::new()));
    }
    for s in [Status::Ok, Status::Warn, Status::Danger, Status::Info] {
        v.push(t.status(s));
    }
    v.extend([
        t.chip(true),
        t.chip(false),
        t.backdrop(Style::new().add_modifier(Modifier::BOLD)),
        t.selected(),
        t.active_tab(),
        t.active_subtab(),
        t.button(true, true),
        t.button(false, false),
        t.search_hit(Style::new()),
        t.insertion_mark(Style::new()),
        t.candidate_mark(Style::new(), false, false),
        t.candidate_mark(Style::new(), true, true),
        t.hovered(Style::new()),
        t.key_label(),
        t.accented(),
        t.muted(),
    ]);
    v
}

#[test]
fn http_status_follows_the_class_and_is_always_bold() {
    for t in every_theme() {
        let s = |c| t.http_status(c);
        for c in [
            None,
            Some(100),
            Some(204),
            Some(301),
            Some(418),
            Some(599),
            Some(7),
        ] {
            assert!(s(c).add_modifier.contains(Modifier::BOLD), "{c:?}");
        }
        if t.depth() == Depth::None {
            continue;
        }
        assert_eq!(s(None).fg, Some(t.text_muted));
        assert_eq!(s(Some(101)).fg, Some(t.text_muted));
        assert_eq!(s(Some(200)).fg, Some(t.ok));
        assert_eq!(s(Some(302)).fg, Some(t.info));
        assert_eq!(s(Some(404)).fg, Some(t.warn));
        assert_eq!(s(Some(503)).fg, Some(t.danger));
        // Outside 100–599 is an error: danger, like 5xx (REDESIGN §2.2 ERR).
        assert_eq!(s(Some(42)).fg, Some(t.danger));
        assert_eq!(s(Some(600)).fg, Some(t.danger));
        assert_eq!(s(Some(42)), s(Some(503)));
    }
    // QA: 4xx and 5xx differ by shape where they may share a colour.
    for d in [Depth::C16, Depth::None] {
        for v in [Variant::Dark, Variant::Light] {
            let t = Theme::builtin(v, d);
            let (c4, c5) = (t.http_status(Some(404)), t.http_status(Some(503)));
            assert_ne!(c4, c5, "{v:?} {d:?}");
            assert!(c5.add_modifier.contains(Modifier::UNDERLINED));
            assert!(!c4.add_modifier.contains(Modifier::UNDERLINED));
        }
    }
    assert!(!Theme::dark()
        .http_status(Some(503))
        .add_modifier
        .contains(Modifier::UNDERLINED));
    // A syntax override of a class reaches the helper.
    let o = file::parse(
        std::path::Path::new("theme.toml"),
        "[syntax]\n\"http.status_2xx\" = \"#010203\"\n",
    )
    .map(|(o, _)| o)
    .unwrap_or_default();
    let t = Resolved::new(PaletteId::Graphite, &o)
        .0
        .at(Depth::TrueColor);
    assert_eq!(t.http_status(Some(200)).fg, Some(Color::Rgb(1, 2, 3)));
}

#[test]
fn http_method_marks_state_changing_methods() {
    for t in every_theme() {
        for safe in [&b"GET"[..], b"HEAD", b"OPTIONS", b"TRACE"] {
            let st = t.http_method(safe);
            assert_eq!(st.fg, Some(t.text));
            assert!(!st.add_modifier.contains(Modifier::BOLD));
        }
        for unsafe_ in [&b"POST"[..], b"PUT", b"PATCH", b"DELETE", b"get", b""] {
            let st = t.http_method(unsafe_);
            assert_eq!(st.fg, t.syntax.http_method.fg);
            assert!(st.add_modifier.contains(Modifier::BOLD));
        }
    }
}

#[test]
fn severity_includes_critical_and_marks_it_by_shape_in_low_colour() {
    for t in every_theme() {
        let crit = t.severity(Severity::Critical);
        let high = t.severity(Severity::High);
        assert!(crit.add_modifier.contains(Modifier::BOLD));
        assert_eq!(t.severity(Severity::None), t.severity(Severity::Info));
        match t.depth() {
            Depth::C16 | Depth::None => {
                assert!(crit.add_modifier.contains(Modifier::UNDERLINED));
                assert!(!high.add_modifier.contains(Modifier::UNDERLINED));
            }
            _ => {
                assert!(!crit.add_modifier.contains(Modifier::UNDERLINED));
                assert_ne!(crit.fg, high.fg, "critical has its own colour");
            }
        }
        if t.depth() == Depth::C16 {
            assert_eq!(crit.fg, Some(Color::LightMagenta));
        }
    }
    let t = Theme::dark();
    assert_eq!(
        t.severity(Severity::Critical).fg,
        Some(Color::Rgb(0xff, 0x5f, 0x87))
    );
    assert_eq!(t.severity(Severity::Medium).fg, Some(t.warn));
}

#[test]
fn scope_marks_map_to_status_roles() {
    use hexe_core::sitemap::ScopeMark;
    for t in every_theme() {
        assert_eq!(t.scope(ScopeRole::In).fg, Some(t.ok));
        assert_eq!(t.scope(ScopeRole::Partly).fg, Some(t.warn));
        assert_eq!(t.scope(ScopeRole::Out).fg, Some(t.warn));
        assert_eq!(t.scope(ScopeRole::Excluded).fg, Some(t.text_disabled));
    }
    assert_eq!(ScopeRole::from(ScopeMark::Partial), ScopeRole::Partly);
    assert_eq!(ScopeRole::from(ScopeMark::In), ScopeRole::In);
    assert_eq!(ScopeRole::from(ScopeMark::Out), ScopeRole::Out);
}

#[test]
fn diff_is_a_background_reverse_in_16_and_a_shape_without_colour() {
    let kinds = [ChangeKind::Added, ChangeKind::Removed, ChangeKind::Modified];
    for t in every_theme() {
        let bgs = [t.diff_add, t.diff_remove, t.diff_change];
        for (k, bg) in kinds.into_iter().zip(bgs) {
            let st = t.diff(k);
            match t.depth() {
                Depth::TrueColor | Depth::C256 => {
                    assert_eq!((st.fg, st.bg), (Some(t.text), Some(bg)), "{k:?}");
                }
                Depth::C16 => {
                    assert_eq!((st.fg, st.bg), (Some(bg), None), "{k:?}");
                    assert!(st.add_modifier.contains(Modifier::REVERSED));
                    // QA: a change is underlined too (light remove = change = red).
                    assert_eq!(
                        st.add_modifier.contains(Modifier::UNDERLINED),
                        k == ChangeKind::Modified,
                        "{k:?}"
                    );
                }
                Depth::None => {
                    assert!(colourless(st));
                    let m = if k == ChangeKind::Modified {
                        Modifier::UNDERLINED
                    } else {
                        Modifier::REVERSED
                    };
                    assert!(st.add_modifier.contains(m), "{k:?}");
                }
            }
        }
    }
    let d16 = Theme::builtin(Variant::Dark, Depth::C16);
    assert_eq!(
        [d16.diff_add, d16.diff_remove, d16.diff_change],
        [Color::Green, Color::Red, Color::Yellow]
    );
    let l16 = Theme::builtin(Variant::Light, Depth::C16);
    assert_eq!(l16.diff_change, Color::Red);
    // REDESIGN §2.2: the 256 cells are pinned to hues, not greys.
    let d256 = Theme::builtin(Variant::Dark, Depth::C256);
    assert_eq!(
        [d256.diff_add, d256.diff_remove, d256.diff_change],
        [Color::Indexed(22), Color::Indexed(52), Color::Indexed(58)]
    );
}

#[test]
fn chips_are_reverse_bold_when_on_at_every_depth() {
    for t in every_theme() {
        let on = t.chip(true);
        assert!(on
            .add_modifier
            .contains(Modifier::BOLD | Modifier::REVERSED));
        assert_eq!(on.fg, Some(t.key));
        let off = t.chip(false);
        assert_eq!(off, t.muted());
        assert!(!off.add_modifier.contains(Modifier::REVERSED));
    }
}

/// A-534: `insertion` is a background only; a candidate is `text`
/// underlined, never the insertion colour as a foreground.
#[test]
fn insertion_is_never_a_foreground() {
    for t in every_theme() {
        for marked in [false, true] {
            let st = t.candidate_mark(Style::new(), false, marked);
            // `Reset` is the default colour (16 colours, none), not a hue.
            if t.insertion != Color::Reset {
                assert_ne!(
                    st.fg,
                    Some(t.insertion),
                    "{:?} {:?}",
                    t.palette(),
                    t.depth()
                );
            }
            assert!(st.add_modifier.contains(Modifier::UNDERLINED));
            let hot = t.candidate_mark(Style::new(), true, marked);
            if !t.reverse_states() {
                assert_eq!(hot.bg, Some(t.insertion));
                assert_ne!(hot.fg, Some(t.insertion));
            }
        }
    }
    let g = Theme::dark();
    assert_eq!(
        g.candidate_mark(Style::new(), false, false).fg,
        Some(g.text)
    );
}

/// A-531/A-532: in 16 colours the accent, warn, info and danger differ in
/// colour or modifiers on both backgrounds.
#[test]
fn sixteen_colour_state_roles_are_distinct() {
    for v in [Variant::Dark, Variant::Light] {
        let t = Theme::builtin(v, Depth::C16);
        let accent = t.accented();
        let warn = t.status(Status::Warn);
        let info = t.status(Status::Info);
        let danger = t.status(Status::Danger);
        let differ = |a: Style, b: Style| a.fg != b.fg || a.add_modifier != b.add_modifier;
        assert!(differ(accent, warn), "{v:?} accent = warn");
        assert!(differ(accent, info), "{v:?} accent = info");
        assert!(differ(accent, danger), "{v:?} accent = danger");
        assert!(differ(warn, danger), "{v:?} warn = danger");
        // And the accent is no status hue at all.
        for s in [warn, info, danger, t.status(Status::Ok)] {
            assert_ne!(accent.fg, s.fg, "{v:?}");
        }
        assert_ne!(t.accent, t.syntax.json_number.fg.unwrap_or_default());
    }
    let d = Theme::builtin(Variant::Dark, Depth::C16);
    assert_eq!(
        (d.accent, d.border_focus),
        (Color::LightCyan, Color::LightCyan)
    );
    assert_eq!(d.warn, Color::Yellow);
    let l = Theme::builtin(Variant::Light, Depth::C16);
    assert_eq!((l.accent, l.border_focus), (Color::Magenta, Color::Magenta));
    assert_eq!(l.warn, Color::Red);
}

/// REDESIGN §2.2 `none`: no colour in any helper and no SGR 2 anywhere.
#[test]
fn no_colour_depth_emits_no_colour_and_no_dim() {
    for p in PaletteId::ALL {
        let t = Theme::builtin(p, Depth::None);
        for st in helper_styles(&t) {
            assert!(colourless(st), "{p:?}: {st:?}");
            assert!(!st.add_modifier.contains(Modifier::DIM), "{p:?}: {st:?}");
        }
        for s in Syn::ALL {
            assert!(colourless(t.syntax.get(*s)));
        }
    }
    for t in every_theme() {
        for st in helper_styles(&t) {
            assert!(!st.add_modifier.contains(Modifier::DIM), "{st:?}");
        }
    }
}

#[test]
fn the_backdrop_is_the_border_colour_or_nothing() {
    let busy = Style::new()
        .fg(Color::Red)
        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED | Modifier::REVERSED | Modifier::DIM);
    for t in every_theme() {
        let st = t.backdrop(busy);
        assert!(st.add_modifier.is_empty(), "{st:?}");
        assert!(!st.sub_modifier.contains(Modifier::ITALIC));
        if t.depth() == Depth::None {
            assert_eq!(st.fg, Some(Color::Red), "nothing recoloured");
        } else {
            assert_eq!(st.fg, Some(t.border));
        }
    }
    assert_eq!(
        Theme::builtin(Variant::Dark, Depth::C16).backdrop(busy).fg,
        Some(Color::DarkGray)
    );
}

#[test]
fn danger_is_bold_where_warn_shares_its_colour() {
    let l = Theme::builtin(Variant::Light, Depth::C16);
    assert!(l
        .status(Status::Danger)
        .add_modifier
        .contains(Modifier::BOLD));
    assert!(!l.status(Status::Warn).add_modifier.contains(Modifier::BOLD));
    let d = Theme::builtin(Variant::Dark, Depth::C16);
    assert!(!d
        .status(Status::Danger)
        .add_modifier
        .contains(Modifier::BOLD));
    assert_eq!(Theme::dark().status(Status::Ok).fg, Some(Theme::dark().ok));
}

/// The high-contrast palettes meet their own targets (REDESIGN §2.2:
/// text ≥ 13, muted ≥ 7, disabled ≥ 4.5, borders ≥ 3 on `bg`).
#[test]
fn high_contrast_palettes_meet_their_targets() {
    use super::color::contrast;
    for p in [PaletteId::HighContrast, PaletteId::HighContrastLight] {
        let r = Resolved::new(p, &file::ThemeOverrides::default()).0;
        let on_bg = |t: Tok| contrast(r.get(t).hex, r.get(Tok::Bg).hex);
        assert!(on_bg(Tok::Text) >= 13.0, "{p:?}");
        assert!(on_bg(Tok::TextMuted) >= 7.0, "{p:?}");
        // UX: muted stays ≥ 7 where it is drawn, not only on `bg`.
        for bg in [Tok::Surface, Tok::Selection] {
            let c = contrast(r.get(Tok::TextMuted).hex, r.get(bg).hex);
            assert!(c >= 7.0, "{p:?} muted on {}: {c:.2}", bg.name());
        }
        assert!(on_bg(Tok::TextDisabled) >= 4.5, "{p:?}");
        assert!(on_bg(Tok::Border) >= 3.0, "{p:?}");
        for t in [
            Tok::RoleName,
            Tok::RoleKeyword,
            Tok::Escape,
            Tok::HighlightPink,
        ] {
            assert!(on_bg(t) >= 7.0, "{p:?} {}", t.name());
        }
        assert!(r.contrast_issues().is_empty(), "{:?}", r.contrast_issues());
    }
    // A graphite border passes its recessive band but would fail as a
    // high-contrast one: the tables differ.
    let g = Resolved::new(PaletteId::Graphite, &file::ThemeOverrides::default()).0;
    assert!(contrast(g.get(Tok::Border).hex, g.get(Tok::Bg).hex) < 3.0);
    let o = file::parse(
        std::path::Path::new("theme.toml"),
        "inherits = \"high-contrast\"\n[ui]\nborder = \"#333333\"\n",
    )
    .map(|(o, _)| o)
    .unwrap_or_default();
    let inputs = ThemeInputs {
        overrides: o,
        ..ThemeInputs::default()
    };
    let (_, w) = inputs.build();
    assert!(
        w.iter().any(|w| w.starts_with("border on bg")),
        "a user high-contrast theme is held to the high-contrast table: {w:?}"
    );
}

/// The WP-01 spec measurements (REDESIGN §2.2 "Measured").
#[test]
fn disabled_text_now_passes_on_surfaces() {
    use super::color::contrast;
    let ratio = |p: PaletteId, a: Tok, b: Tok| {
        let r = Resolved::new(p, &file::ThemeOverrides::default()).0;
        contrast(r.get(a).hex, r.get(b).hex)
    };
    let near = |x: f64, want: f64| (x - want).abs() < 0.06;
    let g = ratio(PaletteId::Graphite, Tok::TextDisabled, Tok::Surface);
    assert!(near(g, 3.55), "{g}");
    let l = ratio(PaletteId::GraphiteLight, Tok::TextDisabled, Tok::Surface);
    assert!(near(l, 3.62), "{l}");
    let n = ratio(PaletteId::Nightshade, Tok::TextDisabled, Tok::Surface);
    assert!(near(n, 3.71), "{n}");
}

fn reload(state: &mut crate::app::AppState, config_toml: &str) -> crate::config::Config {
    let config = match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-test"),
        &crate::config::Sources {
            config: Some(config_toml.to_owned()),
            keymap: Some(String::new()),
            theme: None,
        },
    ) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    state.handle_config_event(crate::config::watch::ConfigEvent::Reloaded(Arc::new(
        config.clone(),
    )));
    config
}

/// `[ui] theme = "nightshade"` hot-reloads; every new name is accepted
/// without a warning; an unknown name warns (and falls back to `auto`,
/// see the WP-01 deviations).
#[test]
fn ui_theme_names_hot_reload() {
    let keymap = match crate::keymap::Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let mut state = crate::app::AppState::new(keymap);
    assert_eq!(state.theme.palette(), PaletteId::Graphite);
    let c = reload(
        &mut state,
        "[ui]\ntheme = \"nightshade\"\ncolor = \"truecolor\"\n",
    );
    assert!(
        !c.warnings.iter().any(|w| w.message.contains("theme")),
        "{:?}",
        c.warnings
    );
    assert_eq!(state.theme.palette(), PaletteId::Nightshade);
    assert_eq!(state.theme.bg, Color::Rgb(0x14, 0x12, 0x19));
    for id in PaletteId::ALL {
        let c = reload(
            &mut state,
            &format!("[ui]\ntheme = \"{}\"\ncolor = \"truecolor\"\n", id.name()),
        );
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
        assert_eq!(state.theme.palette(), id);
    }
    reload(
        &mut state,
        "[ui]\ntheme = \"light\"\ncolor = \"truecolor\"\n",
    );
    assert_eq!(state.theme.palette(), PaletteId::GraphiteLight);
    let c = reload(
        &mut state,
        "[ui]\ntheme = \"bogus\"\ncolor = \"truecolor\"\n",
    );
    assert!(
        c.warnings
            .iter()
            .any(|w| w.message.contains("[ui] theme `bogus`")),
        "{:?}",
        c.warnings
    );
}

/// UX: the high-contrast palettes override every status-coloured swatch
/// (no graphite `warn`/`danger`/`ok`/`info` hex survives in them, e.g.
/// `highlight.yellow` or `escape`), and `warn` is a hue of its own next to
/// the accent and `danger`.
#[test]
fn high_contrast_palettes_carry_no_graphite_status_colour() {
    use super::color::Rgb;
    let graphite = Resolved::new(PaletteId::Graphite, &file::ThemeOverrides::default()).0;
    let light = Resolved::new(PaletteId::GraphiteLight, &file::ThemeOverrides::default()).0;
    let status = [Tok::Danger, Tok::Warn, Tok::Ok, Tok::Info];
    let old: Vec<Rgb> = status
        .iter()
        .flat_map(|t| [graphite.get(*t).hex, light.get(*t).hex])
        .collect();
    for p in [PaletteId::HighContrast, PaletteId::HighContrastLight] {
        let r = Resolved::new(p, &file::ThemeOverrides::default()).0;
        for tok in Tok::ALL {
            assert!(
                !old.contains(&r.get(*tok).hex),
                "{p:?} {} keeps a graphite status colour",
                tok.name()
            );
        }
        assert_eq!(r.get(Tok::HighlightYellow).hex, r.get(Tok::Warn).hex);
        assert_eq!(r.get(Tok::Escape).hex, r.get(Tok::Warn).hex);
    }
    // high-contrast-light: warn is olive, not a third red-brown beside the
    // accent and danger (its green channel leads its red one less).
    let hcl = Resolved::new(
        PaletteId::HighContrastLight,
        &file::ThemeOverrides::default(),
    )
    .0;
    let Rgb(r, g, _) = hcl.get(Tok::Warn).hex;
    assert!(
        g >= r,
        "warn should be olive, got {}",
        hcl.get(Tok::Warn).hex
    );
}
