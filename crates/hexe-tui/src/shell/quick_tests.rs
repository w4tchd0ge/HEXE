//! Q1: the quick menus (navigation and mode menu) and the two list modes
//! (Mark rows, Resize panes) through the whole UI — snapshots at 80×24,
//! 120×40 and 60×16 under both shells and three colour depths, keyboard and
//! mouse, the keymap (rebinding a letter, `ctrl+g` alone), stacking over the
//! Apprentice window, and the guards (unique letters, every row an action).

use super::quick_menu::{QuickKind, ShellCmd, ShellMode};
use super::Shell;
use crate::action::Action;
use crate::app::{AppState, Overlay};
use crate::hit::HitTarget;
use crate::keymap::{Context, KeyChord, Keymap, KeymapFile};
use crate::testkit::App;
use crate::theme::Depth;
use crate::tools::ToolId;

fn keymap_with(extra: &str) -> Keymap {
    let mut km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    if !extra.is_empty() {
        let file = match KeymapFile::parse(extra) {
            Ok(f) => f,
            Err(e) => panic!("{e}"),
        };
        if let Err(e) = km.merge(&file) {
            panic!("{e}");
        }
    }
    km
}

fn state_with(extra: &str) -> AppState {
    let mut s = AppState::new(keymap_with(extra));
    s.proxy.history = Some(20);
    s.tools[ToolId::Proxy.index()] =
        Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
    s
}

fn lens(mut s: AppState) -> AppState {
    s.theme_inputs.shell = Shell::Lens;
    s.theme = s.theme.with_shell(Shell::Lens);
    s
}

fn app(s: AppState, w: u16, h: u16) -> App {
    let mut app = App::with_state(s, w, h);
    app.settle();
    app
}

fn traffic(w: u16, h: u16) -> App {
    app(lens(state_with("")), w, h)
}

fn recast() -> App {
    let mut s = state_with("");
    s.tools[ToolId::Recast.index()] = Box::new(crate::tools::recast::tests::tab_with_response());
    s.apply(Action::SwitchToRecast);
    app(s, 80, 24)
}

fn open_kind(app: &App) -> Option<QuickKind> {
    match &app.state.overlay {
        Some(Overlay::Quick(q)) => Some(q.kind),
        _ => None,
    }
}

fn chord(s: &str) -> KeyChord {
    match s.parse() {
        Ok(c) => c,
        Err(e) => panic!("{s}: {e}"),
    }
}

// ---- snapshots ---------------------------------------------------------------

#[test]
fn navigation_menu_snapshots() {
    let mut a = traffic(80, 24);
    a.keys("ctrl+g");
    assert_eq!(open_kind(&a), Some(QuickKind::Go));
    insta::assert_snapshot!("go_menu_lens_80x24", a.screen());
    insta::assert_snapshot!("go_menu_lens_80x24_styled", a.styled());
    insta::assert_snapshot!("go_menu_lens_80x24_c16", a.styled_at(Depth::C16));
    insta::assert_snapshot!("go_menu_lens_80x24_none", a.styled_at(Depth::None));
    a.resize(120, 40);
    insta::assert_snapshot!("go_menu_lens_120x40", a.screen());
    a.resize(60, 16);
    insta::assert_snapshot!("go_menu_lens_60x16", a.screen());
}

#[tokio::test]
async fn mode_menu_snapshots() {
    let mut a = recast();
    a.keys("f8");
    assert_eq!(open_kind(&a), Some(QuickKind::Mode));
    insta::assert_snapshot!("mode_menu_lens_80x24", a.screen());
    insta::assert_snapshot!("mode_menu_lens_80x24_styled", a.styled());
    insta::assert_snapshot!("mode_menu_lens_80x24_c16", a.styled_at(Depth::C16));
    insta::assert_snapshot!("mode_menu_lens_80x24_none", a.styled_at(Depth::None));
    a.resize(120, 40);
    insta::assert_snapshot!("mode_menu_lens_120x40", a.screen());
    a.resize(60, 16);
    insta::assert_snapshot!("mode_menu_lens_60x16", a.screen());
}

#[tokio::test]
async fn the_frames_sit_where_the_mocks_put_them() {
    // Mock 1: 52 cells wide from column 14, now 55 from column 12 with the
    // `Learn` block's rows (Q7); the frame's top at row 4.
    let mut a = traffic(80, 24);
    a.keys("ctrl+g");
    let screen = a.screen();
    let lines: Vec<&str> = screen.lines().collect();
    let top = lines
        .iter()
        .position(|l| l.contains("┏ Go to ━"))
        .unwrap_or_else(|| panic!("{screen}"));
    let line = lines[top];
    let x = line.chars().position(|c| c == '┏').unwrap_or(0);
    let end = line.chars().position(|c| c == '┓').unwrap_or(0);
    assert_eq!((x, end - x + 1), (12, 55), "{screen}");
    assert!(lines[top + 1].contains("Lenses") && lines[top + 1].contains("Tools and pages"));
    assert!(lines[top + 2].contains("▸ Traffic") && lines[top + 2].contains("20"));
    // Mock 2: 58 wide from column 11, the frame from row 6.
    let mut m = recast();
    m.keys("f8");
    let screen = m.screen();
    let lines: Vec<&str> = screen.lines().collect();
    let top = lines
        .iter()
        .position(|l| l.contains("┏ Mode ━"))
        .unwrap_or_else(|| panic!("{screen}"));
    let line = lines[top];
    let x = line.chars().position(|c| c == '┏').unwrap_or(0);
    let end = line.chars().position(|c| c == '┓').unwrap_or(0);
    assert_eq!((top, x, end - x + 1), (6, 11, 58), "{screen}");
    assert!(lines[top + 2].contains("▸ Insertion points   show where a payload can go"));
    assert!(lines[top + 2].contains("F9 ┃"), "{screen}");
    assert!(lines[top + 5].contains("hold requests · now off"));
    assert!(lines[top + 7].contains("Esc leaves any mode"));
}

#[test]
fn the_status_line_names_the_menu_and_its_keys() {
    let mut a = traffic(80, 24);
    a.keys("ctrl+g");
    let last = a.screen().lines().last().unwrap_or_default().to_owned();
    assert!(
        last.starts_with(" Traffic › Go to │ Intercept off"),
        "{last}"
    );
    assert!(
        last.trim_end()
            .ends_with("letter go · Enter go · Esc close"),
        "{last}"
    );
    a.keys("f8");
    let last = a.screen().lines().last().unwrap_or_default().to_owned();
    assert!(
        last.starts_with(" Traffic › Mode │ Intercept off"),
        "{last}"
    );
    assert!(
        last.trim_end().ends_with("letter enter · Esc close"),
        "{last}"
    );
    // `Esc close` is a live control: a click closes the menu.
    let (x, y) = a.find_text("Esc close");
    a.click(x + 1, y);
    assert_eq!(open_kind(&a), None);
}

// ---- keyboard ------------------------------------------------------------------

#[test]
fn ctrl_g_opens_from_a_list_and_f_goes_to_findings() {
    let mut a = traffic(80, 24);
    a.keys("ctrl+g f");
    assert_eq!(open_kind(&a), None);
    assert_eq!(a.active(), ToolId::Findings);
    // The kitty spelling is the same action.
    let mut a = traffic(80, 24);
    a.keys("ctrl+shift+g");
    assert_eq!(open_kind(&a), Some(QuickKind::Go));
    // Findings gave up ctrl+shift+g.
    let km = keymap_with("");
    assert_eq!(
        km.lookup(&[], &chord("ctrl+shift+g")).map(Action::id),
        Some("shell.go_menu")
    );
    assert_eq!(
        km.lookup(&[], &chord("ctrl+g")).map(Action::id),
        Some("shell.go_menu")
    );
}

#[tokio::test]
async fn it_opens_from_inside_a_request_editor_and_changes_no_byte() {
    let mut a = recast();
    assert!(a.chain().contains(&Context::Editor), "{:?}", a.chain());
    let before = a
        .state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .map(|e| e.editor.message().as_bytes().to_vec());
    a.keys("ctrl+g");
    assert_eq!(open_kind(&a), Some(QuickKind::Go));
    // A letter runs the row, it is not typed.
    a.keys("esc");
    assert_eq!(open_kind(&a), None);
    let after = a
        .state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .map(|e| e.editor.message().as_bytes().to_vec());
    assert_eq!(before, after);
    assert!(a.chain().contains(&Context::Editor), "focus came back");
    a.keys("ctrl+g f");
    assert_eq!(a.active(), ToolId::Findings);
}

#[test]
fn a_keymap_with_only_ctrl_g_still_opens_it() {
    let s = lens(state_with("[global]\n\"shell.go_menu\" = \"ctrl+g\"\n"));
    let mut a = app(s, 80, 24);
    a.keys("ctrl+g");
    assert_eq!(open_kind(&a), Some(QuickKind::Go));
    a.keys("f");
    assert_eq!(a.active(), ToolId::Findings);
}

#[test]
fn tab_arrows_and_enter_run_the_selected_row() {
    let mut a = traffic(80, 24);
    a.keys("ctrl+g down");
    let sel = |a: &App| match &a.state.overlay {
        Some(Overlay::Quick(q)) => q.selected,
        _ => None,
    };
    let menu = a.state.quick_rows(QuickKind::Go);
    let name = |i: Option<usize>| i.and_then(|i| menu.rows.get(i)).map(|r| r.name.clone());
    assert_eq!(name(sel(&a)).as_deref(), Some("Held"));
    a.keys("up up");
    // Up wraps to the column's last row: the `Learn` block's (Q7).
    assert_eq!(
        name(sel(&a)).as_deref(),
        Some("Open example project"),
        "up wraps"
    );
    a.keys("home down right");
    assert_eq!(name(sel(&a)).as_deref(), Some("Ritual"));
    a.keys("left");
    assert_eq!(name(sel(&a)).as_deref(), Some("Held"));
    a.keys("home tab");
    assert_eq!(name(sel(&a)).as_deref(), Some("Held"));
    a.keys("home right enter");
    assert_eq!(open_kind(&a), None);
    assert_eq!(a.active(), ToolId::Recast);
}

#[test]
fn esc_the_opening_chord_and_the_other_menu_close_or_swap() {
    let mut a = traffic(80, 24);
    a.keys("ctrl+g esc");
    assert_eq!(open_kind(&a), None);
    a.keys("ctrl+g ctrl+g");
    assert_eq!(open_kind(&a), None, "the chord again closes it");
    a.keys("ctrl+g f8");
    assert_eq!(open_kind(&a), Some(QuickKind::Mode));
    a.keys("ctrl+g");
    assert_eq!(open_kind(&a), Some(QuickKind::Go));
    // An unbound key is ignored, nothing reaches the list.
    let before = a.state.active;
    a.keys("q space");
    assert_eq!(open_kind(&a), Some(QuickKind::Go));
    assert_eq!(a.state.active, before);
    // The palette replaces it.
    a.keys("ctrl+p");
    assert!(matches!(a.state.overlay, Some(Overlay::Palette(_))));
}

#[test]
fn it_opens_from_a_text_field_but_not_over_the_palette_or_a_dialog() {
    let mut a = traffic(80, 24);
    a.keys("/");
    assert!(a.chain().contains(&Context::TextInput), "{:?}", a.chain());
    a.keys("ctrl+g");
    assert_eq!(open_kind(&a), Some(QuickKind::Go));
    a.keys("esc");
    // The palette and a dialog keep the keys.
    let mut a = traffic(80, 24);
    a.keys("ctrl+p ctrl+g");
    assert!(matches!(a.state.overlay, Some(Overlay::Palette(_))));
    let mut a = traffic(80, 24);
    a.keys("ctrl+q ctrl+g");
    assert!(matches!(a.state.overlay, Some(Overlay::Dialog(_))));
    a.keys("f8");
    assert!(matches!(a.state.overlay, Some(Overlay::Dialog(_))));
}

#[test]
fn it_stacks_over_the_apprentice_window_without_denying_anything() {
    let mut a = traffic(160, 45);
    a.act(Action::Apprentice(crate::apprentice::ApprenticeCmd::Toggle));
    assert!(matches!(a.state.overlay, Some(Overlay::Apprentice(_))));
    let toasts = a.toasts_shown();
    a.keys("ctrl+g");
    assert_eq!(open_kind(&a), Some(QuickKind::Go));
    assert!(a.state.apprentice.beneath.is_some(), "the window waits");
    a.keys("esc");
    assert!(matches!(a.state.overlay, Some(Overlay::Apprentice(_))));
    assert_eq!(a.toasts_shown(), toasts, "nothing was denied or said");
    // `a` (the Apprentice, AP3) zooms from the window to its lens, denying
    // nothing; the window comes back on its own key.
    a.keys("ctrl+g a");
    assert_eq!(a.state.overlay, None);
    assert_eq!(a.active(), ToolId::Apprentice);
    assert_eq!(a.toasts_shown(), toasts, "nothing was denied or said");
    a.keys("ctrl+shift+a");
    assert!(matches!(a.state.overlay, Some(Overlay::Apprentice(_))));
    // A row that goes elsewhere leaves the window (hidden, as its rule).
    a.keys("ctrl+g f");
    assert_eq!(a.state.overlay, None);
    assert!(a.state.apprentice.beneath.is_none());
    assert_eq!(a.active(), ToolId::Findings);
}

// ---- the keymap ----------------------------------------------------------------

#[test]
fn a_rebound_letter_moves_the_highlight_and_shows_in_help() {
    // `n` is a letter of `Findings`: highlighted inside the name.
    let s = lens(state_with("[go_menu]\n\"findings.show\" = \"n\"\n"));
    let mut a = app(s, 80, 24);
    a.keys("ctrl+g");
    let menu = a.state.quick_rows(QuickKind::Go);
    let findings = menu.rows.iter().find(|r| r.name == "Findings");
    assert_eq!(findings.and_then(|r| r.key), Some(chord("n")));
    let none = a.styled_at(Depth::None);
    assert!(none.contains("Findings"), "{none}");
    a.keys("f");
    assert_eq!(open_kind(&a), Some(QuickKind::Go), "f is no longer bound");
    a.keys("n");
    assert_eq!(a.active(), ToolId::Findings);
    // `z` is not: drawn as a key cell before the name.
    let s = lens(state_with("[go_menu]\n\"findings.show\" = \"z\"\n"));
    let mut a = app(s, 80, 24);
    a.keys("ctrl+g");
    assert!(a.screen().contains("z Findings"), "{}", a.screen());
    // Help lists the Go to menu with the new key.
    let groups = crate::help::groups(&a.state.help_source());
    let group = groups
        .iter()
        .find(|g| g.title == "Go to menu")
        .unwrap_or_else(|| panic!("no Go to menu group"));
    let row = group
        .rows
        .iter()
        .find(|r| r.title == "Go to Findings")
        .unwrap_or_else(|| panic!("no Findings row"));
    assert!(row.keys.iter().any(|k| k.label == "z"), "{:?}", row.keys);
}

#[test]
fn with_no_colour_every_letter_is_still_bold_and_underlined() {
    let mut a = traffic(80, 24);
    a.keys("ctrl+g");
    let menu = a.state.quick_rows(QuickKind::Go);
    let buf = a.buffer().clone();
    // Every row's key cell carries bold + underline (survives `none`).
    let mut found = 0;
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            let cell = &buf[(x, y)];
            if cell
                .modifier
                .contains(ratatui::style::Modifier::BOLD | ratatui::style::Modifier::UNDERLINED)
            {
                found += 1;
            }
        }
    }
    let keyed = menu.rows.iter().filter(|r| r.key.is_some()).count();
    assert!(
        found >= keyed,
        "{found} marked cells for {keyed} keyed rows"
    );
    insta::assert_snapshot!("go_menu_letters_none", a.styled_at(Depth::None));
}

#[test]
fn every_letter_maps_to_one_row_and_every_row_is_a_palette_action() {
    let all = Action::all();
    let s = state_with("");
    for kind in [QuickKind::Go, QuickKind::Mode] {
        let menu = s.quick_rows(kind);
        let mut keys = Vec::new();
        for row in &menu.rows {
            assert!(
                all.contains(&row.action),
                "{kind:?} {}: not a palette action",
                row.name
            );
            let Some(key) = row.key else {
                // The one row without a letter (user decision 2026-12-30).
                let replay = Action::Replay(crate::action::ReplayCmd::Show);
                assert_eq!(row.action, replay, "{kind:?} {}: no key", row.name);
                continue;
            };
            assert!(!keys.contains(&key), "{kind:?}: {key} twice");
            keys.push(key);
            // A default letter is a letter of the name, or a digit cell;
            // the `Learn` rows' provisional letters draw as a key cell
            // before the name (`shell.md` L20, keybindings §3.11).
            let learn = super::quick_menu::go_learn_rows(false, false)
                .into_iter()
                .chain(super::quick_menu::go_learn_rows(true, false))
                .any(|(a, _)| a == row.action);
            // Playtest B4: so does the browser row's (every letter of
            // its name is another row's).
            let learn = learn || row.action == super::quick_menu::go_browser_row().0;
            // And the Messages row's, which kept the Dashboard's `d`.
            let learn = learn || row.action == super::quick_menu::go_session_rows(false)[0].0;
            if let Some(c) = super::quick_menu::key_char(&key).filter(|_| !learn) {
                assert!(
                    c.is_ascii_digit() || super::quick_menu::letter_at(&row.name, c).is_some(),
                    "{} {c}",
                    row.name
                );
            }
        }
    }
    // The keymap check reports no conflict in either menu context.
    let km = keymap_with("");
    let issues = km.check(crate::keymap::KNOWN_CHAINS);
    let conflicts: Vec<_> = issues
        .iter()
        .filter(|i| i.severity() == crate::keymap::Severity::Error)
        .collect();
    assert!(conflicts.is_empty(), "{conflicts:#?}");
    // A user duplicate is a conflict there (and the later row loses it).
    let dup = keymap_with("[go_menu]\n\"lens.held\" = \"t\"\n");
    assert!(dup
        .check(crate::keymap::KNOWN_CHAINS)
        .iter()
        .any(|i| i.severity() == crate::keymap::Severity::Error));
    let mut s = lens(AppState::new(dup));
    s.theme = s.theme.with_shell(Shell::Lens);
    let menu = s.quick_rows(QuickKind::Go);
    let held = menu.rows.iter().find(|r| r.name == "Held");
    assert_eq!(held.and_then(|r| r.key), None);
}

#[test]
fn the_mode_menu_chords_resolve_everywhere() {
    let km = keymap_with("");
    for chain in crate::keymap::KNOWN_CHAINS {
        // (Vim mode owns the editor's keys: `editor-vim.md` §6.)
        if chain.contains(&Context::Resize) || chain.contains(&Context::EditorVim) {
            continue;
        }
        assert_eq!(
            km.lookup(chain, &chord("f8")).map(Action::id),
            Some("shell.mode_menu"),
            "{chain:?}"
        );
        assert_eq!(
            km.lookup(chain, &chord("ctrl+g")).map(Action::id),
            Some("shell.go_menu"),
            "{chain:?}"
        );
    }
}

// ---- mouse ---------------------------------------------------------------------

#[test]
fn a_click_runs_a_row_hover_lights_it_and_a_click_outside_closes() {
    let mut a = traffic(80, 24);
    a.keys("ctrl+g");
    let (x, y) = a.find_text("Scry");
    a.hover(x, y);
    // A row is a button carrying its own action (an anchor for the tutorial).
    assert!(matches!(
        a.hits().hit(x, y),
        Some(HitTarget::Button(b)) if **b == Action::SelectTab(ToolId::Scry.tab())
    ));
    a.click(x, y);
    assert_eq!(open_kind(&a), None);
    assert_eq!(a.active(), ToolId::Scry);
    let mut a = traffic(80, 24);
    a.keys("ctrl+g");
    a.click(1, 2);
    assert_eq!(open_kind(&a), None);
    assert_eq!(a.active(), ToolId::Proxy, "the click was swallowed");
    // The wheel moves the selection.
    a.keys("ctrl+g");
    let (x, y) = a.find_text("Held");
    a.wheel(x, y, 1);
    assert!(matches!(&a.state.overlay, Some(Overlay::Quick(q)) if q.selected == Some(1)));
}

/// User 2026-12-29: a right click escapes the menu, wherever it lands.
#[test]
fn a_right_click_closes_the_menu_and_does_nothing_else() {
    for on_a_row in [false, true] {
        let mut a = traffic(80, 24);
        a.keys("ctrl+g");
        let (x, y) = if on_a_row {
            a.find_text("Scry")
        } else {
            (1, 2)
        };
        a.right_click(x, y);
        assert!(a.state.overlay.is_none(), "row {on_a_row}: {}", a.screen());
        assert_eq!(a.active(), ToolId::Proxy, "row {on_a_row}");
        assert!(a.state.menu_runs.is_empty(), "{:?}", a.state.menu_runs);
    }
}

/// The view's title opens the menu, and a click on it with either button
/// closes it again: with the panel, collapsed, and without one.
#[test]
fn the_title_closes_the_menu_it_opened() {
    for (w, collapsed) in [(120, false), (120, true), (80, false)] {
        let mut a = traffic(w, 40);
        if collapsed {
            a.act(Action::Shell(ShellCmd::RailToggle)).settle();
        }
        let (x, y) = a.find_text("Traffic");
        for right in [false, true] {
            a.click(x, y);
            assert_eq!(open_kind(&a), Some(QuickKind::Go), "{w} {collapsed}");
            if right {
                a.right_click(x, y);
            } else {
                a.click(x, y);
            }
            assert!(a.state.overlay.is_none(), "{w} {collapsed} {right}");
        }
    }
}

#[test]
fn a_disabled_row_says_why_and_stays_open() {
    // Extensions has no request to reveal points in.
    let mut s = lens(state_with(""));
    s.apply(Action::SelectTab(ToolId::Extensions.tab()));
    let mut a = app(s, 80, 24);
    a.keys("f8 i");
    assert_eq!(open_kind(&a), Some(QuickKind::Mode));
    assert!(
        a.toast().contains("select a request first"),
        "{}",
        a.toast()
    );
}

// ---- modes ---------------------------------------------------------------------

#[tokio::test]
async fn f8_then_i_enters_insertion_mode_and_f9_still_does() {
    let mut a = recast();
    a.keys("f8 i");
    assert!(a.state.insertion.is_some());
    a.keys("esc");
    assert!(a.state.insertion.is_none());
    a.keys("f9");
    assert!(a.state.insertion.is_some());
    // The mode menu shows it on.
    a.keys("f8");
    let menu = a.state.quick_rows(QuickKind::Mode);
    assert!(menu.rows.first().is_some_and(|r| r.on));
    a.keys("i");
    assert!(a.state.insertion.is_none(), "its row leaves it");
}

#[test]
fn mark_rows_marks_unmarks_all_clear_and_esc_leaves() {
    let mut a = traffic(80, 24);
    a.keys("f8 m");
    assert_eq!(a.state.mode, Some(ShellMode::MarkRows));
    assert_eq!(a.chain().first(), Some(&Context::MarkRows));
    let marked = |a: &App| {
        a.state
            .active_tool()
            .map_or(0, |t| crate::tools::marks_of(t).marked_count())
    };
    let selected = |a: &App| {
        a.state
            .active_tool()
            .and_then(|t| {
                crate::tools::sources_of(t).compare_source(crate::tools::ComparePart::Request)
            })
            .is_some()
    };
    let _ = selected;
    a.keys("space");
    assert_eq!(marked(&a), 1);
    a.keys("space");
    assert_eq!(marked(&a), 2, "the cursor moved down one");
    a.keys("up space");
    assert_eq!(marked(&a), 1, "space unmarks");
    let last = a.screen().lines().last().unwrap_or_default().to_owned();
    assert!(last.starts_with(" Mark rows · 1 marked"), "{last}");
    insta::assert_snapshot!("mark_rows_80x24", a.screen());
    insta::assert_snapshot!("mark_rows_80x24_none", a.styled_at(Depth::None));
    a.keys("c");
    assert_eq!(marked(&a), 0);
    assert_eq!(
        a.state.mode,
        Some(ShellMode::MarkRows),
        "clear keeps the mode"
    );
    a.keys("a");
    assert_eq!(marked(&a), 20);
    a.keys("esc");
    assert_eq!(a.state.mode, None);
    assert_eq!(marked(&a), 0, "leaving drops the marks");
}

#[test]
fn the_plus_cue_is_drawn_on_marked_rows_in_every_depth() {
    let mut a = traffic(80, 24);
    a.keys("f8 m space space");
    let screen = a.screen();
    let plus = screen
        .lines()
        .filter(|l| l.chars().nth(1) == Some('+'))
        .count();
    assert_eq!(plus, 2, "{screen}");
    a.keys("esc");
    let screen = a.screen();
    assert!(
        screen.lines().all(|l| l.chars().nth(1) != Some('+')),
        "{screen}"
    );
}

#[test]
fn act_on_marked_rows_applies_to_the_set_and_ends_the_mode() {
    let mut a = traffic(80, 24);
    a.keys("f8 m space space enter");
    let title = match &a.state.overlay {
        Some(Overlay::Menu(m)) => m.title.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(title.as_deref(), Some("Act on 2 marked"));
    a.keys("esc");
    // Delete asks about both rows; the marks wait for the answer (QA-1721).
    a.keys("delete");
    match &a.state.overlay {
        Some(Overlay::Dialog(d)) => assert_eq!(d.title, "Delete 2 requests?"),
        other => panic!("{other:?}"),
    }
    assert_eq!(a.state.mode, Some(ShellMode::MarkRows));
    a.keys("esc");
    // Cancel: the mode and the marked set exactly as they were.
    assert_eq!(a.state.mode, Some(ShellMode::MarkRows));
    assert_eq!(
        a.state
            .active_tool()
            .map(|t| crate::tools::marks_of(t).marked_count()),
        Some(2)
    );
    // Confirm: the delete uses the marks and the mode ends.
    a.keys("delete");
    assert!(matches!(a.state.overlay, Some(Overlay::Dialog(_))));
    a.tick(1000).keys("y").settle();
    assert!(a.state.overlay.is_none(), "{:?}", a.state.overlay);
    assert_eq!(a.state.mode, None);
    assert_eq!(
        a.state
            .active_tool()
            .map(|t| crate::tools::marks_of(t).marked_count()),
        Some(0)
    );
    // Highlight from the menu reaches every marked row.
    a.keys("f8 m space space .");
    assert!(matches!(a.state.overlay, Some(Overlay::Menu(_))));
    a.keys("enter enter");
    assert_eq!(a.state.mode, None);
    assert!(a.toast().contains("2 requests"), "{}", a.toast());
}

#[tokio::test]
async fn mark_rows_is_refused_where_the_list_takes_no_marks() {
    // Q3: Recast's bench takes marks once it has an item; with none, there
    // is nothing to mark.
    let mut s = lens(state_with(""));
    s.tools[ToolId::Recast.index()] = Box::new(crate::tools::recast::Recast::default());
    s.apply(Action::SwitchToRecast);
    let mut a = app(s, 80, 24);
    a.keys("f8 m");
    assert_eq!(a.state.mode, None);
    assert!(
        a.toast().contains("this list has no marks"),
        "{}",
        a.toast()
    );
    // In the mode, `space` is the mark key, not the Space menu.
    let km = keymap_with("");
    let chain = [
        Context::MarkRows,
        Context::List,
        Context::History,
        Context::Proxy,
    ];
    assert_eq!(
        km.lookup(&chain, &chord("space")).map(Action::id),
        Some("mark.toggle")
    );
}

#[tokio::test]
async fn resize_panes_moves_the_split_turns_resets_and_esc_leaves() {
    let mut a = recast();
    let ratio = |a: &App| {
        a.state
            .active_tool()
            .map(|t| t.resizable().split_ratio())
            .unwrap_or_default()
    };
    let before = ratio(&a);
    a.keys("f8 r");
    assert!(matches!(a.state.mode, Some(ShellMode::Resize { .. })));
    assert_eq!(a.chain(), vec![Context::Resize]);
    a.keys("right right");
    let moved = ratio(&a);
    assert_ne!(moved, before);
    assert!(moved.first() > before.first(), "{moved:?} vs {before:?}");
    let last = a.screen().lines().last().unwrap_or_default().to_owned();
    assert!(last.starts_with(" Resize panes"), "{last}");
    assert!(last.contains("Esc done"), "{last}");
    insta::assert_snapshot!("resize_panes_80x24", a.screen());
    // The active gutter is drawn heavy.
    assert!(a.screen().contains('┃'), "{}", a.screen());
    a.keys("0");
    assert_eq!(ratio(&a), before, "0 resets");
    a.keys("shift+right esc");
    assert_eq!(a.state.mode, None);
    // What persists is the moved layout.
    let persisted = a
        .state
        .active_tool()
        .map(|t| t.resizable().split_persist().1);
    assert!(persisted.flatten().is_some());
    // The modified-F11 chords still work outside the mode.
    let now = ratio(&a);
    a.keys("shift+f11");
    assert_ne!(ratio(&a), now);
}

#[test]
fn resize_panes_is_refused_with_one_pane() {
    let mut s = state_with("");
    s.apply(Action::SelectTab(ToolId::Extensions.tab()));
    let mut a = app(s, 80, 24);
    a.keys("f8");
    let menu = a.state.quick_rows(QuickKind::Mode);
    let row = menu.rows.iter().find(|r| r.name == "Resize panes");
    if a.state.gutters.is_empty() {
        assert_eq!(
            row.and_then(|r| r.disabled.clone()).as_deref(),
            Some("one pane here")
        );
    }
}

#[test]
fn one_mode_at_a_time() {
    // At 120 cells the Traffic list and the exchange are two columns with a
    // gutter, so both modes are on offer at once (at 80 the list alone has
    // no split).
    let mut a = traffic(120, 40);
    a.keys("f8 m");
    assert_eq!(a.state.mode, Some(ShellMode::MarkRows));
    a.keys("f8 r");
    assert!(matches!(a.state.mode, Some(ShellMode::Resize { .. })));
    a.keys("f8 r");
    assert_eq!(a.state.mode, None, "its own row leaves it");
}

/// U4 × Q1: under the lens the Traffic list alone fills the body, so
/// Resize panes moves the headings' edges there (P-DE-14); E3:
/// the peek's rule is a divider; an opened exchange's request │ response is
/// the split it moves, and only that one.
#[test]
fn resize_panes_under_the_lens_follows_the_traffic_layout() {
    let mut a = traffic(80, 24);
    let reason = |a: &App| {
        a.state
            .quick_rows(QuickKind::Mode)
            .rows
            .iter()
            .find(|r| r.name == "Resize panes")
            .and_then(|r| r.disabled.clone())
    };
    let ratio = |a: &App| {
        a.state
            .active_tool()
            .map(|t| t.resizable().split_ratio())
            .unwrap_or_default()
    };
    // The list alone.
    a.keys("f8 m");
    assert_eq!(a.state.mode, Some(ShellMode::MarkRows));
    let column = crate::tools::COLUMN_BOUNDARY;
    assert!(
        a.state.gutters.iter().all(|(b, _)| *b >= column),
        "the list has no pane divider: {:?}",
        a.state.gutters
    );
    assert_eq!(reason(&a), None);
    a.keys("f8 r");
    assert!(
        matches!(a.state.mode, Some(ShellMode::Resize { boundary, .. }) if boundary >= column),
        "{:?}",
        a.state.mode
    );
    a.keys("esc");
    assert_eq!(a.state.mode, None);
    // E3: the peek's rule is the list/peek divider (boundary 0).
    a.keys("v");
    assert!(!a.state.gutters.is_empty(), "{}", a.screen());
    assert_eq!(reason(&a), None);
    a.act(Action::Shell(super::quick_menu::ShellCmd::ResizePanes));
    assert!(
        matches!(a.state.mode, Some(ShellMode::Resize { boundary: 0, .. })),
        "{:?}",
        a.state.mode
    );
    a.keys("esc");
    assert_eq!(a.state.mode, None);
    // An opened exchange: request │ response over the whole body.
    let before = ratio(&a);
    a.keys("enter");
    assert!(!a.state.gutters.is_empty(), "{}", a.screen());
    assert_eq!(reason(&a), None);
    a.keys("f8 r");
    assert!(
        matches!(a.state.mode, Some(ShellMode::Resize { boundary: 1, .. })),
        "{:?}",
        a.state.mode
    );
    let area = a.state.screen_resize_area().unwrap_or_default();
    let rows = a
        .state
        .active_tool()
        .is_some_and(|t| t.resizable().split_boundary_horizontal(1, area));
    a.keys(if rows { "down down" } else { "right right" });
    let moved = ratio(&a);
    assert_eq!(moved.first(), before.first(), "the hidden split stays");
    assert!(moved.get(1) > before.get(1), "{moved:?} vs {before:?}");
    assert!(
        a.screen().contains(if rows { '━' } else { '┃' }),
        "{}",
        a.screen()
    );
    insta::assert_snapshot!("resize_panes_lens_exchange_80x24", a.screen());
    a.keys("esc");
    assert_eq!(a.state.mode, None);
    // The direct chord moves the same split, never the hidden one.
    let now = ratio(&a);
    a.keys("shift+f11");
    assert_eq!(ratio(&a).first(), now.first());
}

/// QA-1881: the `NN/MM %` on the status line is read from the frame that
/// moved the gutter, so it changes with every key that moves the split and
/// matches the split itself (never the previous step).
#[test]
fn resize_panes_percentage_follows_the_gutter_in_the_same_frame() {
    for (w, h) in [(80, 24), (100, 30)] {
        let mut a = traffic(w, h);
        a.keys("enter f8 r");
        assert!(matches!(a.state.mode, Some(ShellMode::Resize { .. })));
        let area = a.state.screen_resize_area().unwrap_or_default();
        let rows = a
            .state
            .active_tool()
            .is_some_and(|t| t.resizable().split_boundary_horizontal(1, area));
        let step = if rows { "up" } else { "left" };
        let figure = |a: &App| -> u32 {
            let last = a.screen().lines().last().unwrap_or_default().to_owned();
            let at = last.find(" %").unwrap_or_else(|| panic!("{last}"));
            let head = &last[..at];
            let slash = head.rfind('/').unwrap_or(0);
            let num = head[..slash]
                .rsplit(' ')
                .next()
                .and_then(|n| n.parse().ok());
            num.unwrap_or_else(|| panic!("{last}"))
        };
        // The split's own percentage, from the gutter this frame drew.
        let actual = |a: &App| -> u32 {
            let area = a.state.screen_resize_area().unwrap_or_default();
            let g = a
                .state
                .gutters
                .iter()
                .find(|(b, _)| *b == 1)
                .map(|(_, g)| *g)
                .unwrap_or_default();
            let (span, at) = if rows {
                (area.height, g.y.saturating_sub(area.y))
            } else {
                (area.width, g.x.saturating_sub(area.x))
            };
            u32::from(at) * 100 / u32::from(span.max(1))
        };
        assert_eq!(figure(&a), actual(&a), "{w}x{h}: on entry");
        let mut last = figure(&a);
        for k in 0..4 {
            a.keys(step);
            let now = figure(&a);
            assert_eq!(now, actual(&a), "{w}x{h}: key {k}\n{}", a.screen());
            assert!(
                now < last,
                "{w}x{h}: key {k} moved the figure ({last} → {now})"
            );
            last = now;
        }
    }
}

/// QA-2590: a built-in tab's stacked form under the lens shell (Extensions
/// below 80 columns: the lower pane's header rule is the splitter, and it
/// starts with one cell of rule fill before the title). The readout says
/// the split's real shares, not `0/100 %`, and follows the keys.
#[test]
fn resize_panes_percentage_reads_a_stacked_built_in_tab() {
    let mut a = app(lens(state_with("")), 78, 30);
    a.act(Action::SelectTab(ToolId::Extensions.tab()));
    a.settle();
    a.keys("f8 r");
    assert!(
        matches!(a.state.mode, Some(ShellMode::Resize { boundary: 0, .. })),
        "{}",
        a.screen()
    );
    let area = a.state.screen_resize_area().unwrap_or_default();
    assert!(
        a.state
            .active_tool()
            .is_some_and(|t| t.resizable().split_boundary_horizontal(0, area)),
        "stacked below 80 columns"
    );
    let figure = |a: &App| -> u32 {
        let last = a.screen().lines().last().unwrap_or_default().to_owned();
        let at = last.find(" %").unwrap_or_else(|| panic!("{last}"));
        let head = &last[..at];
        let slash = head.rfind('/').unwrap_or_else(|| panic!("{last}"));
        head[..slash]
            .rsplit(' ')
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("{last}"))
    };
    let drawn = |a: &App| -> u32 {
        let area = a.state.screen_resize_area().unwrap_or_default();
        let y = a
            .state
            .gutters
            .iter()
            .filter(|(b, _)| *b == 0)
            .map(|(_, g)| g.y)
            .min()
            .unwrap_or_else(|| panic!("no gutter\n{}", a.screen()));
        u32::from(y.saturating_sub(area.y)) * 100 / u32::from(area.height.max(1))
    };
    let first = figure(&a);
    assert_eq!(first, drawn(&a), "{}", a.screen());
    assert!((30..=60).contains(&first), "{first}\n{}", a.screen());
    a.keys("down");
    let now = figure(&a);
    assert_eq!(now, drawn(&a), "{}", a.screen());
    assert!(now > first, "{first} → {now}\n{}", a.screen());
}

/// L23 (U5 review): pushing a split into its clamp says `at minimum` on the
/// status line; a move that changes the split again clears it.
#[test]
fn resize_panes_at_the_clamp_says_at_minimum() {
    let mut a = traffic(80, 24);
    a.keys("enter f8 r");
    assert!(matches!(a.state.mode, Some(ShellMode::Resize { .. })));
    let area = a.state.screen_resize_area().unwrap_or_default();
    let rows = a
        .state
        .active_tool()
        .is_some_and(|t| t.resizable().split_boundary_horizontal(1, area));
    let (grow, back) = if rows {
        ("shift+down", "up")
    } else {
        ("shift+right", "left")
    };
    let status = |a: &App| a.screen().lines().last().unwrap_or_default().to_owned();
    assert!(!status(&a).contains("at minimum"), "{}", status(&a));
    for _ in 0..20 {
        a.keys(grow);
    }
    assert!(
        matches!(a.state.mode, Some(ShellMode::Resize { at_limit: true, .. })),
        "{:?}",
        a.state.mode
    );
    assert!(status(&a).contains("· at minimum"), "{}", status(&a));
    a.keys(back);
    assert!(!status(&a).contains("at minimum"), "{}", status(&a));
}

/// The Resize panes row as drawn: enabled over the lens list alone (80×24:
/// its headings' edges, P-DE-14) and over the list/exchange split (120×40).
#[test]
fn the_resize_row_snapshots_over_the_list_and_the_split() {
    let mut a = traffic(80, 24);
    a.keys("f8");
    let screen = a.screen();
    assert!(!screen.contains("one pane here"), "{screen}");
    insta::assert_snapshot!("mode_menu_resize_columns_80x24", screen);
    insta::assert_snapshot!("mode_menu_resize_columns_80x24_styled", a.styled());
    let mut a = traffic(120, 40);
    a.keys("f8");
    let screen = a.screen();
    assert!(screen.contains("arrows move the split"), "{screen}");
    assert!(!screen.contains("one pane here"), "{screen}");
    insta::assert_snapshot!("mode_menu_resize_enabled_120x40", screen);
    a.keys("r");
    assert!(matches!(
        a.state.mode,
        Some(ShellMode::Resize { boundary: 0, .. })
    ));
}

// ---- sizes -----------------------------------------------------------------------

#[test]
fn too_small_and_resizing_while_open_never_panic() {
    for kind in ["ctrl+g", "f8"] {
        let mut a = traffic(80, 24);
        a.keys(kind);
        for (w, h) in [(59, 15), (20, 5), (1, 1), (60, 16), (200, 60), (80, 24)] {
            a.resize(w, h);
            let _ = a.screen();
        }
        a.keys("down tab enter");
    }
    let mut a = traffic(80, 24);
    a.keys("f8 r");
    a.resize(10, 4);
    a.keys("right left up down tab 0 o esc");
    let mut a = traffic(80, 24);
    a.keys("f8 m a");
    a.resize(5, 3);
    a.keys("enter esc esc");
}

/// QA-1882: a click on `Mark rows · N marked` opens `Act on N marked` (the
/// mode menu only with nothing marked), and the Space menu's Act group lists
/// the marked set's own actions — Delete behind its one confirm included.
#[test]
fn the_mark_rows_status_text_and_the_space_menu_act_on_the_marked_set() {
    let mut a = traffic(120, 40);
    a.keys("f8 m");
    // Nothing marked: the label opens the mode menu.
    let (x, y) = a.find_text("Mark rows · 0 marked");
    a.click(x, y);
    assert_eq!(open_kind(&a), Some(QuickKind::Mode));
    a.keys("esc");
    a.keys("space space space");
    let (x, y) = a.find_text("Mark rows · 3 marked");
    a.click(x, y);
    match &a.state.overlay {
        Some(Overlay::Menu(m)) => assert_eq!(m.title.as_deref(), Some("Act on 3 marked")),
        other => panic!("{other:?}"),
    }
    a.keys("esc");
    assert_eq!(a.state.mode, Some(ShellMode::MarkRows));
    // The Space menu's Act group: the marked set's actions lead it.
    let rows = a.state.quick_rows(QuickKind::Space);
    let act: Vec<(String, bool)> = rows
        .rows
        .iter()
        .filter(|r| r.column == 1)
        .map(|r| (r.name.clone(), r.enabled()))
        .collect();
    for want in ["highlight…", "copy 3 URLs", "delete 3 requests…"] {
        assert!(
            act.iter().any(|(n, on)| n == want && *on),
            "{want} in {act:?}"
        );
    }
    // By mouse: Space menu, click `delete 3 requests…`, one confirm.
    a.act(Action::Shell(super::quick_menu::ShellCmd::SpaceMenu));
    assert_eq!(open_kind(&a), Some(QuickKind::Space), "{}", a.screen());
    let (x, y) = a.find_text("delete 3 requests…");
    a.click(x, y);
    match &a.state.overlay {
        Some(Overlay::Dialog(d)) => assert_eq!(d.title, "Delete 3 requests?"),
        other => panic!("{other:?}\n{}", a.screen()),
    }
    a.keys("esc");
    assert_eq!(a.state.mode, Some(ShellMode::MarkRows));
    assert_eq!(
        a.state
            .active_tool()
            .map(|t| crate::tools::marks_of(t).marked_count()),
        Some(3)
    );
    // `highlight…` opens the marked set's menu.
    a.act(Action::Shell(super::quick_menu::ShellCmd::SpaceMenu));
    let (x, y) = a.find_text("highlight…");
    a.click(x, y);
    match &a.state.overlay {
        Some(Overlay::Menu(m)) => assert_eq!(m.title.as_deref(), Some("Act on 3 marked")),
        other => panic!("{other:?}"),
    }
}

/// QA-1883: `/` while marking keeps the mode and every mark; the filter
/// field takes its own letters (`c`/`a` type, they do not clear or mark
/// all), and only `Esc` or the mode's own leave ends it.
#[test]
fn filtering_while_marking_keeps_the_mode_and_the_marks() {
    let mut a = traffic(120, 40);
    a.keys("f8 m a");
    let n = a
        .state
        .active_tool()
        .map_or(0, |t| crate::tools::marks_of(t).marked_count());
    assert!(n > 0);
    a.keys("/");
    assert_eq!(a.state.mode, Some(ShellMode::MarkRows), "{}", a.screen());
    a.type_text("cat");
    assert_eq!(
        a.state
            .active_tool()
            .map(|t| crate::tools::marks_of(t).marked_count()),
        Some(n)
    );
    a.keys("enter");
    assert_eq!(a.state.mode, Some(ShellMode::MarkRows), "{}", a.screen());
    assert_eq!(
        a.state
            .active_tool()
            .map(|t| crate::tools::marks_of(t).marked_count()),
        Some(n)
    );
    // Back on the list the mode's keys work again.
    assert_eq!(a.chain().first(), Some(&Context::MarkRows));
    // `/` then `Esc` closes the field only.
    a.keys("/ esc");
    assert_eq!(a.state.mode, Some(ShellMode::MarkRows));
    assert_eq!(
        a.state
            .active_tool()
            .map(|t| crate::tools::marks_of(t).marked_count()),
        Some(n)
    );
    a.keys("esc");
    assert_eq!(a.state.mode, None);
}

/// QA-1720: a click in Mark rows marks the row it lands on, never the row
/// that was selected before the click (the mark then fed `Delete N`).
#[test]
fn a_click_in_mark_rows_marks_the_clicked_row_not_the_selected_one() {
    let mut a = traffic(80, 24);
    a.keys("f8 m");
    let rows: Vec<(u16, u64)> = (0..24u16)
        .filter_map(|y| match a.hits().hit(10, y) {
            Some(HitTarget::Row { row, .. }) => Some((y, *row)),
            _ => None,
        })
        .collect();
    let marked = |a: &App| -> Vec<u64> {
        let Some(t) = a.state.active_tool() else {
            return Vec::new();
        };
        (0..20)
            .filter(|r| crate::tools::marks_of(t).is_marked_row(0, *r))
            .collect()
    };
    let (y, row) = rows.get(8).copied().unwrap_or_else(|| panic!("{rows:?}"));
    a.click(10, y);
    assert_eq!(marked(&a), vec![row], "{}", a.screen());
    let (y2, row2) = rows.get(12).copied().unwrap_or_else(|| panic!("{rows:?}"));
    a.click(10, y2);
    assert_eq!(marked(&a), vec![row, row2]);
    // A second click on a marked row unmarks that row only.
    a.click(10, y);
    assert_eq!(marked(&a), vec![row2]);
    // Act on the set: Delete names one request.
    a.keys("enter");
    a.keys("esc delete");
    match &a.state.overlay {
        Some(Overlay::Dialog(d)) => assert_eq!(d.title, "Delete 1 request?"),
        other => panic!("{other:?}"),
    }
}
