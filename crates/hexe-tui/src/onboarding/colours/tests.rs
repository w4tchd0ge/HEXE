//! The "Your colours" state machine: preselection, rows, swatches, the
//! custom field and what each close writes (`onboarding.md` §7).

use super::*;
use crate::keymap::{KeyChord, Mods};

fn key(k: Key) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, k))
}

fn first() -> ColoursChoice {
    ColoursChoice::new(ThemeChoice::Auto, AccentChoice::Default, true)
}

#[test]
fn the_first_start_preselects_match_my_terminal_and_default() {
    let c = first();
    assert_eq!(c.row(), PaletteRow::Auto);
    assert_eq!(c.current_swatch(), Swatch::Default);
    assert_eq!(c.preview(), (ThemeChoice::Auto, AccentChoice::Default));
    assert_eq!(c.skip_label(), "[ Skip ]");
    // A reopen stands on the settings it found.
    let c = ColoursChoice::new(
        ThemeChoice::Palette(PaletteId::Nightshade),
        AccentChoice::Preset(Preset::Berry),
        false,
    );
    assert_eq!(c.row(), PaletteRow::Fixed(PaletteId::Nightshade));
    assert_eq!(c.current_swatch(), Swatch::Preset(Preset::Berry));
    assert_eq!(c.skip_label(), "[ Cancel ]");
    // `ansi` has no row: nothing is previewed until the user moves.
    let c = ColoursChoice::new(ThemeChoice::Ansi, AccentChoice::Default, false);
    assert_eq!(c.preview().0, ThemeChoice::Ansi);
}

#[test]
fn arrows_preview_rows_and_swatches_and_enter_writes_both() {
    let mut c = first();
    assert_eq!(c.handle(&Action::ScrollDown), Outcome::Preview);
    assert_eq!(c.handle(&Action::ScrollDown), Outcome::Preview);
    assert_eq!(c.row(), PaletteRow::Fixed(PaletteId::GraphiteLight));
    assert_eq!(c.handle(&key(Key::Right)), Outcome::Preview);
    assert_eq!(c.current_swatch(), Swatch::Preset(Preset::Ember));
    assert_eq!(c.focus, Focus::Accents);
    // Past the end stays (no preview change).
    assert_eq!(c.handle(&Action::ScrollTop), Outcome::Preview);
    assert_eq!(c.handle(&Action::ScrollTop), Outcome::Open);
    assert_eq!(
        c.handle(&Action::Confirm),
        Outcome::Close(Write::Choice(
            ThemeChoice::Auto,
            AccentChoice::Preset(Preset::Ember)
        ))
    );
}

#[test]
fn esc_and_skip_write_nothing() {
    let mut c = first();
    c.handle(&Action::ScrollDown);
    assert_eq!(c.handle(&Action::Cancel), Outcome::Close(Write::Nothing));
    let mut c = first();
    assert_eq!(
        c.handle(&Action::Colours(ColCmd::Skip)),
        Outcome::Close(Write::Nothing)
    );
    // Tab to [ Skip ], Enter.
    let mut c = first();
    for _ in 0..3 {
        c.handle(&Action::FocusNext);
    }
    assert_eq!(c.focus, Focus::Skip);
    assert_eq!(c.handle(&Action::Confirm), Outcome::Close(Write::Nothing));
    assert_eq!(
        c.handle(&Action::CommandPalette),
        Outcome::Run(Action::CommandPalette)
    );
}

#[test]
fn the_custom_field_validates_live_and_keeps_the_last_colour() {
    let mut c = first();
    assert_eq!(c.handle(&Action::Colours(ColCmd::Accent(7))), Outcome::Open);
    assert_eq!(c.focus, Focus::Custom);
    assert!(c.custom_invalid());
    // Enter on an empty field stays open and says so.
    assert_eq!(c.handle(&Action::Confirm), Outcome::Open);
    assert!(c.invalid_use);
    // `12a` is already a colour (`#rgb`); `12ab3` is not, so `#12a` stays.
    for ch in "12ab3".chars() {
        c.handle(&key(Key::Char(ch)));
    }
    assert!(c.custom_invalid());
    assert_eq!(c.accent(), AccentChoice::Custom(Rgb(0x11, 0x22, 0xaa)));
    assert_eq!(c.handle(&key(Key::Char('4'))), Outcome::Preview);
    assert_eq!(c.accent(), AccentChoice::Custom(Rgb(0x12, 0xab, 0x34)));
    assert!(!c.invalid_use);
    // Mid-edit the last colour stays previewed.
    c.handle(&key(Key::Backspace));
    assert!(c.custom_invalid());
    assert_eq!(c.accent(), AccentChoice::Custom(Rgb(0x12, 0xab, 0x34)));
    // Arrows move the caret here, not the swatch; j types.
    c.handle(&key(Key::Left));
    assert_eq!(c.current_swatch(), Swatch::Custom);
    c.handle(&Action::Paste("zz".into()));
    assert!(c.custom_invalid());
    assert_eq!(c.handle(&Action::Colours(ColCmd::Use)), Outcome::Open);
    // A pasted colour with its `#`.
    let mut c = first();
    c.handle(&Action::Colours(ColCmd::Accent(7)));
    assert_eq!(c.handle(&Action::Paste("#7D2A9A".into())), Outcome::Preview);
    assert_eq!(
        c.handle(&Action::Confirm),
        Outcome::Close(Write::Choice(
            ThemeChoice::Auto,
            AccentChoice::Custom(Rgb(0x7d, 0x2a, 0x9a))
        ))
    );
}

#[test]
fn custom_text_parses_only_colours() {
    assert_eq!(parse_custom(" 7d2a9a "), Some(Rgb(0x7d, 0x2a, 0x9a)));
    assert_eq!(parse_custom("#abc"), Some(Rgb(0xaa, 0xbb, 0xcc)));
    for bad in [
        "",
        "#",
        "plum",
        "#12345",
        "1234567",
        "#7d2a9a00",
        "é",
        "\u{1b}[0m",
    ] {
        assert_eq!(parse_custom(bad), None, "{bad:?}");
    }
}

#[test]
fn clicks_select_and_a_reopen_previews_only_what_moved() {
    let mut c = ColoursChoice::new(
        ThemeChoice::Palette(PaletteId::HighContrast),
        AccentChoice::Preset(Preset::Teal),
        false,
    );
    assert_eq!(
        c.handle(&Action::Colours(ColCmd::Palette(99))),
        Outcome::Preview
    );
    assert_eq!(c.row(), PaletteRow::Fixed(PaletteId::HighContrastLight));
    assert_eq!(c.preview().1, AccentChoice::Preset(Preset::Teal));
    assert_eq!(
        c.handle(&Action::Colours(ColCmd::Accent(0))),
        Outcome::Preview
    );
    assert_eq!(c.preview().1, AccentChoice::Default);
    // Tab skips the custom field unless Custom… is chosen.
    c.focus = Focus::Accents;
    c.handle(&Action::FocusNext);
    assert_eq!(c.focus, Focus::Use);
}
