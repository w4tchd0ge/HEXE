//! Second-level letters (`docs/ux/shell.md` L19, user request 2026-11-20):
//! each Sections row draws one highlighted letter from `[settings_sections]`
//! while the list has focus, pressing it opens that section with its
//! settings focused, and arriving by ` Go to ` › Settings lands on the list
//! so the next key is a section's letter.

use super::*;
use crate::theme::Depth;
use ratatui::style::Modifier;

const SECTIONS_CHAIN: [Context; 3] = [Context::List, Context::SettingsSections, Context::Settings];
const FIELDS_CHAIN: [Context; 3] = [Context::List, Context::SettingsFields, Context::Settings];

fn focused_title(app: &App) -> &str {
    app.state.tools[ToolId::Settings.index()].focused_title()
}

/// The marked (bold + underlined) cells of the Sections row named `name`,
/// left of the Settings pane, as text; empty when the row draws none.
fn marked(app: &App, name: &str) -> String {
    let buf = app.buffer();
    let w = sections_width(buf.area.width);
    for y in 0..buf.area.height {
        let line: String = (0..w).map(|x| buf[(x, y)].symbol()).collect();
        if !line.contains(&format!(" {name}")) {
            continue;
        }
        return (0..w)
            .filter(|x| {
                buf[(*x, y)]
                    .modifier
                    .contains(Modifier::BOLD | Modifier::UNDERLINED)
            })
            .map(|x| buf[(x, y)].symbol().to_owned())
            .collect();
    }
    panic!("no Sections row {name}:\n{}", app.screen());
}

#[test]
fn arriving_lands_on_the_sections_list_with_its_letters_lit() {
    let dir = dir_with(None);
    let (app, _f) = app_on(dir.path(), 80, 24);
    assert_eq!(app.chain(), SECTIONS_CHAIN);
    assert_eq!(marked(&app, "Mouse"), "M");
    assert_eq!(marked(&app, "Oracle"), "l");
    assert_eq!(marked(&app, "Jobs"), "o");
    // A key that is no letter of the name: a key cell before it.
    assert_eq!(marked(&app, "Tutorial"), "h");
}

#[test]
fn a_letter_opens_its_section_and_focuses_the_settings() {
    let dir = dir_with(None);
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    app.keys("m");
    assert_eq!(app.chain(), FIELDS_CHAIN);
    assert_eq!(focused_title(&app), "Mouse");
    // Focus left the list: the letters are drawn plain (they are not live).
    assert_eq!(marked(&app, "Mouse"), "");
    assert_eq!(marked(&app, "Tutorial"), "");
    // Back on the list (`Esc`), another letter; a lead-cell key works too.
    app.keys("esc");
    app.keys("h");
    assert_eq!(focused_title(&app), "Tutorial");
    // In the fields a section letter is no section key (`m` there is not
    // bound; `h` steps a value).
    app.keys("m");
    assert_eq!(focused_title(&app), "Tutorial");
}

#[test]
fn from_the_navigation_menu_the_next_key_is_a_section_letter() {
    for lens in [false, true] {
        let dir = dir_with(None);
        let (mut app, _f) = app_on(dir.path(), 100, 30);
        if lens {
            app.lens();
        } else {
            // ST0.b: classic-only, delete with the classic shell (the classic half).
            app.classic();
        }
        // From another tool, then fields focus in Settings remembered.
        open(&mut app, SectionId::Proxy);
        app.act(Action::SelectTab(ToolId::Proxy.tab()));
        app.settle();
        app.keys("ctrl+g");
        assert!(
            matches!(app.state.overlay, Some(Overlay::Quick(_))),
            "lens {lens}"
        );
        app.keys("e");
        assert_eq!(app.active(), ToolId::Settings, "lens {lens}");
        assert_eq!(app.chain(), SECTIONS_CHAIN, "lens {lens}");
        app.keys("c");
        assert_eq!(focused_title(&app), "Clipboard", "lens {lens}");
        assert_eq!(app.chain(), FIELDS_CHAIN, "lens {lens}");
    }
}

#[test]
fn a_rebound_letter_moves_the_highlight_and_works() {
    let dir = dir_with(None);
    std::fs::write(
        dir.path().join("keymap.toml"),
        "[settings_sections]\n\"settings.section.mouse\" = \"u\"\n\
         \"settings.section.startup\" = \"m\"\n\
         \"settings.section.proxy\" = \"j\"\n",
    )
    .unwrap();
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    assert_eq!(marked(&app, "Mouse"), "u");
    // `m` is no letter of Startup: drawn before it.
    assert_eq!(marked(&app, "Startup"), "m");
    // `j` is the list's own key (down): it wins, Proxy draws no letter.
    assert_eq!(marked(&app, "Proxy"), "");
    // Help lists the new key with the section's action.
    let groups = crate::help::groups(&app.state.help_source());
    let row = groups
        .iter()
        .flat_map(|g| g.rows.iter())
        .find(|r| r.title == "Settings: Mouse")
        .unwrap_or_else(|| panic!("no Settings: Mouse row in help"));
    assert!(row.keys.iter().any(|k| k.label == "u"), "{:?}", row.keys);
    app.keys("u");
    assert_eq!(focused_title(&app), "Mouse");
    app.keys("esc").keys("m");
    assert_eq!(focused_title(&app), "Startup");
    app.keys("esc").keys("j");
    assert_eq!(app.chain(), SECTIONS_CHAIN, "j moves, it opens nothing");
}

#[test]
fn typing_a_search_or_a_value_never_opens_a_section() {
    let dir = dir_with(None);
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    // The setting search (opened from the list) takes every letter.
    app.keys("/");
    assert!(app.chain().contains(&Context::TextInput));
    app.type_text("z");
    assert!(app.chain().contains(&Context::TextInput));
    assert_ne!(focused_title(&app), "Project");
    app.keys("esc");
    // A value being typed: the section stays.
    open(&mut app, SectionId::Mouse);
    select(&mut app, "Scroll lines");
    app.keys("0");
    assert!(app.chain().contains(&Context::TextInput));
    app.type_text("pcz");
    assert_eq!(focused_title(&app), "Mouse");
    assert!(app.chain().contains(&Context::TextInput));
}

#[test]
fn every_section_has_a_live_unique_default_letter() {
    let km = crate::keymap::Keymap::defaults().unwrap();
    let mut seen: Vec<KeyChord> = Vec::new();
    for s in SectionId::ALL {
        let action = Action::Settings(SettingsCmd::GoSection(s));
        let chords = km.declared(Context::SettingsSections, &action);
        assert!(Action::all().contains(&action), "{s:?} not in the palette");
        // SCOPE-MAN: no letter is free for Scope (keybindings.md §3.11);
        // the palette, the list and Enter reach it until the user settles
        // the provisional letters.
        if s == SectionId::Scope {
            assert!(chords.is_empty(), "{s:?}: {chords:?}");
            continue;
        }
        assert_eq!(chords.len(), 1, "{s:?}: {chords:?}");
        let c = chords[0];
        assert!(!seen.contains(&c), "{s:?}: {c:?} twice");
        seen.push(c);
        // Nothing nearer in the list's chain takes it.
        assert_eq!(km.lookup(&SECTIONS_CHAIN, &c), Some(&action), "{s:?}");
        assert!(Action::all().contains(&action), "{s:?} not in the palette");
    }
    // No duplicate chord anywhere in the context.
    let mut all: Vec<KeyChord> = km
        .declared_in(Context::SettingsSections)
        .into_iter()
        .flat_map(|(_, c)| c.iter().copied())
        .collect();
    let n = all.len();
    all.sort();
    all.dedup();
    assert_eq!(all.len(), n);
}

/// The column where the Sections row named `name` starts its name.
fn name_column(app: &App, name: &str) -> usize {
    let buf = app.buffer();
    let w = sections_width(buf.area.width);
    for y in 0..buf.area.height {
        let line: String = (0..w).map(|x| buf[(x, y)].symbol()).collect();
        if let Some(at) = line.find(&format!(" {name}")) {
            return line[..at].chars().count() + 1;
        }
    }
    panic!("no Sections row {name}:\n{}", app.screen());
}

#[test]
fn no_section_name_moves_when_the_list_loses_focus_regression() {
    // The five rows whose key draws before the name keep a blank key cell
    // unfocused; before, they shifted two cells left on focus change.
    let dir = dir_with(None);
    let (mut app, _f) = app_on(dir.path(), 100, 45);
    let names = ["Tutorial", "Tools", "Actions", "Project", "Mouse"];
    let focused: Vec<usize> = names.iter().map(|n| name_column(&app, n)).collect();
    app.keys("right");
    assert_eq!(app.chain(), FIELDS_CHAIN);
    let unfocused: Vec<usize> = names.iter().map(|n| name_column(&app, n)).collect();
    assert_eq!(focused, unfocused, "{}", app.screen());
    // The blank cell draws no key.
    assert_eq!(marked(&app, "Tutorial"), "");
}

#[test]
fn sections_letters_snapshots() {
    let dir = dir_with(None);
    let (mut app, _f) = app_on(dir.path(), 80, 24);
    assert_screen!(app, "settings_letters_sections_focused");
    for (depth, name) in [
        (Depth::TrueColor, "colour"),
        (Depth::C16, "16"),
        (Depth::None, "none"),
    ] {
        insta::assert_snapshot!(
            format!("settings_letters_focused_80x24_{name}"),
            app.styled_at(depth)
        );
    }
    app.keys("right");
    for (depth, name) in [
        (Depth::TrueColor, "colour"),
        (Depth::C16, "16"),
        (Depth::None, "none"),
    ] {
        insta::assert_snapshot!(
            format!("settings_letters_unfocused_80x24_{name}"),
            app.styled_at(depth)
        );
    }
    let (mut wide, _f) = app_on(dir.path(), 200, 60);
    assert_screen!(wide, "settings_letters_sections_focused");
    insta::assert_snapshot!(
        "settings_letters_focused_200x60_colour",
        wide.styled_at(Depth::TrueColor)
    );
}
