//! Rendering tests: insta snapshots of the main surfaces at 80x24 and
//! 120x40, plus structural checks (focus marker, hit regions, overflow).

use ratatui::backend::TestBackend;
use ratatui::Terminal;

use super::*;
use crate::app::Overlay;
use crate::hit::HitTarget;
use crate::keymap::Keymap;
use crate::palette::Palette;
use crate::tools::ToolId;

fn state() -> AppState {
    match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    }
}

fn draw(state: &AppState, w: u16, h: u16) -> (String, HitMap) {
    let mut term = match Terminal::new(TestBackend::new(w, h)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    let mut hits = HitMap::new();
    if let Err(e) = term.draw(|f| hits = render(state, f)) {
        panic!("{e}");
    }
    let buf = term.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    (out, hits)
}

const SIZES: [(u16, u16); 2] = [(80, 24), (120, 40)];

fn snapshot_both(name: &str, state: &AppState) {
    for (w, h) in SIZES {
        let (screen, _) = draw(state, w, h);
        insta::assert_snapshot!(format!("{name}_{w}x{h}"), screen);
    }
}

#[test]
fn proxy_empty_state() {
    snapshot_both("proxy_empty", &state());
}

#[test]
fn recast_empty_state() {
    let mut s = state();
    s.apply(Action::SwitchToRecast);
    snapshot_both("recast_empty", &s);
}

/// R11: every tool at the 80x24 design target.
#[test]
fn every_tool_at_80x24() {
    let mut s = state();
    s.config_dir = "~/.config/hexe".to_owned();
    // No engine here: the Target slot gets an empty map already built, so
    // its snapshot shows the map's empty state, not `Loading the map…`.
    let target = Box::new(crate::tools::target::surface::tests::empty_target());
    if let Some(slot) = s.tools.get_mut(ToolId::Target.index()) {
        *slot = target;
    }
    for tool in ToolId::ALL {
        s.apply(Action::SelectTab(tool.tab()));
        let (screen, _) = draw(&s, 80, 24);
        let name = tool.title().to_lowercase();
        insta::assert_snapshot!(format!("tool_{name}_80x24"), screen);
    }
}

/// R11: the large end of the range.
#[test]
fn recast_at_200x60() {
    let mut s = state();
    s.apply(Action::SwitchToRecast);
    let (screen, _) = draw(&s, 200, 60);
    insta::assert_snapshot!("recast_200x60", screen);
}

/// R11: a toast takes the status bar's right side at 80 columns.
#[test]
fn proxy_with_a_toast_at_80x24() {
    let mut s = state();
    s.apply(Action::ToggleIntercept);
    let (screen, _) = draw(&s, 80, 24);
    insta::assert_snapshot!("proxy_toast_80x24", screen);
}

/// R11: the palette with the kitty protocol negotiated (no `(kitty)`
/// suffixes, declared chord order) and an empty query.
#[test]
fn palette_with_kitty() {
    let mut s = state();
    s.enhanced_keyboard = true;
    s.apply(Action::CommandPalette);
    snapshot_both("palette_kitty", &s);
    // Send to Ritual sits below the Proxy group (B5 grew it by the
    // WebSocket commands): filter to it.
    if let Some(Overlay::Palette(p)) = &mut s.overlay {
        p.query = "send to ritual".into();
    }
    let (screen, _) = draw(&s, 120, 40);
    assert!(!screen.contains("(kitty)"), "{screen}");
    // Declared order with kitty: the primary chord first.
    assert!(screen.contains("Ctrl+I  Alt+I"), "{screen}");
}

/// R11: the minimum-size boundary. 59x16 and 60x15 are too small, 60x16
/// gets the full layout.
#[test]
fn too_small_boundaries() {
    let s = state();
    for (w, h) in [(59, 16), (60, 15)] {
        let (screen, _) = draw(&s, w, h);
        assert!(screen.contains("Terminal too small"), "{w}x{h}");
        insta::assert_snapshot!(format!("too_small_{w}x{h}"), screen);
    }
    let (screen, hits) = draw(&s, 60, 16);
    assert!(!screen.contains("too small"));
    assert!(!hits.is_empty());
    insta::assert_snapshot!("min_size_60x16", screen);
}

#[test]
fn palette_open_with_filter() {
    // Opened over Proxy the way the app does (it knows what is bound
    // here), so the snapshot shows the J1 ranking: `rec` finds Send to
    // Recast and Go to Recast first.
    let mut s = state();
    s.apply(Action::CommandPalette);
    let Some(Overlay::Palette(p)) = &mut s.overlay else {
        panic!("palette is open");
    };
    p.query = "rec".into();
    p.selected = 1;
    snapshot_both("palette_filter", &s);
}

#[test]
fn quit_dialog() {
    let mut s = state();
    s.apply(Action::Quit);
    snapshot_both("quit_dialog", &s);
}

/// R9: the Quit button uses the danger colour only when something is held.
#[test]
fn quit_button_is_dangerous_only_when_something_is_held() {
    use crate::dialog::Dialog;
    let quit_bg = |s: &AppState| {
        let mut term = match Terminal::new(TestBackend::new(80, 24)) {
            Ok(t) => t,
            Err(e) => panic!("{e}"),
        };
        let mut hits = HitMap::new();
        if let Err(e) = term.draw(|f| hits = render(s, f)) {
            panic!("{e}");
        }
        let buf = term.backend().buffer();
        for y in 0..24 {
            for x in 0..80 {
                if hits.hit(x, y) == Some(&HitTarget::ReleaseButton(Box::new(Action::Confirm))) {
                    return buf[(x, y)].bg;
                }
            }
        }
        panic!("no Quit button");
    };
    let mut s = state();
    s.apply(Action::Quit);
    assert_eq!(quit_bg(&s), s.theme.accent);
    s.overlay = Some(Overlay::Dialog(Dialog::quit(
        &["3 intercepted requests will be dropped".to_owned()],
        "The proxy on 127.0.0.1:8080 will stop",
        String::new(),
    )));
    assert_eq!(quit_bg(&s), s.theme.danger);
    let (screen, _) = draw(&s, 80, 24);
    assert!(screen.contains("3 intercepted requests will be dropped"));
    assert!(!screen.contains("will stop"));
}

/// R10: below 80 columns Recast's request and response stack.
#[test]
fn recast_stacks_below_80_columns() {
    let mut s = state();
    s.apply(Action::SwitchToRecast);
    // The panes are drawn once Recast holds a request.
    s.apply(Action::RecastNewTab);
    // Row 1 is Recast's tab strip; the panes start on row 2.
    // (Tall enough for both, P14.)
    let (screen, _) = draw(&s, 79, 40);
    let lines: Vec<&str> = screen.lines().collect();
    let Some(at) = lines.iter().position(|l| l.contains("▸ Request")) else {
        panic!("{screen}");
    };
    assert!(!lines[at].contains("Response"), "{screen}");
    assert!(
        lines.iter().skip(at + 1).any(|l| l.contains("Response")),
        "{screen}"
    );
    let (screen, _) = draw(&s, 80, 24);
    assert!(
        screen
            .lines()
            .any(|l| l.contains("▸ Request") && l.contains("Response")),
        "{screen}"
    );
}

#[test]
fn too_small_screen() {
    let s = state();
    let (screen, hits) = draw(&s, 50, 12);
    insta::assert_snapshot!("too_small_50x12", screen);
    assert!(screen.contains("Terminal too small"));
    assert!(screen.contains("Ctrl+Q quits"));
    assert!(hits.is_empty());
    // Just below either minimum.
    assert!(draw(&s, MIN_WIDTH - 1, 30).0.contains("too small"));
    assert!(draw(&s, 100, MIN_HEIGHT - 1).0.contains("too small"));
    assert!(!draw(&s, MIN_WIDTH, MIN_HEIGHT).0.contains("too small"));
}

/// QA-195: a context menu is not drawn over the "too small" notice (it is
/// anchored to a layout that is not there); it returns once the terminal
/// is big enough again.
#[test]
fn a_menu_is_hidden_over_the_too_small_notice() {
    use crate::menu::{Item, Menu};
    let mut s = state();
    s.overlay = Some(Overlay::Menu(Menu::new(vec![Item::new(Action::CopyUrl)
        .label("Copy URL")
        .into()])));
    // Too small: the notice shows, the menu does not.
    let (small, hits) = draw(&s, 20, 8);
    assert!(small.contains("Terminal too small"), "{small}");
    assert!(!small.contains("Copy URL"), "{small}");
    assert!(hits.is_empty(), "no menu hit regions while too small");
    // Big enough: the menu is back.
    let (big, _) = draw(&s, 120, 40);
    assert!(big.contains("Copy URL"), "{big}");
}

fn status_line(s: &AppState, w: u16, h: u16) -> String {
    draw(s, w, h)
        .0
        .lines()
        .last()
        .unwrap_or_default()
        .to_owned()
}

/// QA-13b: `/ filter` only where the shell spec section 4 table offers
/// filtering, never in the Transmuter, Scry or detail panes.
#[test]
fn filter_hint_only_where_the_hint_table_has_it() {
    let filters = [
        (ToolId::Proxy, "HTTP history"),
        (ToolId::Ritual, "Results"),
        (ToolId::Target, "Site map"),
        (ToolId::Target, "Contents"),
        // Scanner (M6) does not filter its results yet; no `/ filter` hint.
        (ToolId::Logger, "Logger"),
        (ToolId::Findings, "Findings"),
        (ToolId::Tools, "Tools"),
    ];
    // Signals has one, and not over an empty list, as here.
    let mut s = state();
    for tool in &ToolId::ALL {
        let i = tool.index();
        s.apply(Action::SelectTab(tool.tab()));
        for _ in 0..s.tools[i].panes().specs().len() {
            let pane = s.tools[i].focused_title();
            let status = status_line(&s, 200, 40);
            // U5 (ST0): the empty history offers intercept, not a filter
            // over nothing.
            let empty_proxy = *tool == ToolId::Proxy && pane == "HTTP history";
            let want = filters.contains(&(*tool, pane)) && !empty_proxy;
            assert_eq!(
                status.contains("/ filter"),
                want,
                "{} › {pane}: {status}",
                tool.title()
            );
            s.apply(Action::FocusNext);
        }
    }
}

/// QA-2744 (shell.md L3, L12): at 80 columns (the one-column form) Tab
/// stops only on panes the lens draws, and on each the status line ends
/// with the pinned tail.
#[test]
fn every_pane_keeps_the_palette_hint_at_80_columns() {
    let mut s = state();
    for tool in ToolId::ALL {
        let i = tool.index();
        s.apply(Action::SelectTab(TabId(i as u32)));
        for _ in 0..s.tools[i].panes().specs().len() {
            let (screen, hits) = draw(&s, 80, 24);
            let status = screen
                .lines()
                .last()
                .unwrap_or_default()
                .trim_end()
                .to_owned();
            assert!(
                status.ends_with("^P palette · Space menu")
                    || status.ends_with("^P palette · M-; menu"),
                "{status:?}"
            );
            // The focused pane is drawn (where the tool records its panes).
            let tab = TabId(i as u32);
            let drawn: Vec<usize> = hits
                .regions()
                .iter()
                .filter_map(|(_, t)| match t {
                    HitTarget::Pane { tool, pane } if *tool == tab => Some(*pane),
                    _ => None,
                })
                .collect();
            let focus = s.tools[i].panes().focus();
            assert!(
                drawn.is_empty() || drawn.contains(&focus),
                "{} › pane {focus} focused but not drawn ({drawn:?}):\n{screen}",
                tool.title()
            );
            // The frame loop feeds the layout back before the next key.
            s.drawn(&hits);
            s.apply(Action::FocusNext);
        }
    }
    // Tight: the pin stays, lower-priority hints go first.
    let s = state();
    let status = status_line(&s, 60, 16);
    assert!(status.trim_end().ends_with("^G go to"), "{status:?}");
    assert!(!status.contains("^Q quit"), "{status:?}");
}

#[test]
fn overlays_name_themselves_and_mute_the_hints() {
    let mut s = state();
    s.apply(Action::CommandPalette);
    let (screen, hits) = draw(&s, 120, 40);
    let status = screen.lines().last().unwrap_or_default().to_owned();
    assert!(status.contains(" Traffic › Command palette "), "{status}");
    // R15: no pinned `^P palette` while the palette is open.
    assert!(
        status.trim_end().ends_with("Enter run · Esc close"),
        "{status}"
    );
    assert!(!status.contains("^P"), "{status}");
    // Under the backdrop the hints are not clickable.
    let col = status
        .find("Esc close")
        .map(|b| status[..b].chars().count())
        .unwrap_or(0);
    assert_eq!(
        hits.hit(u16::try_from(col).unwrap_or(0), 39),
        Some(&HitTarget::Backdrop)
    );
    s.apply(Action::Cancel);
    s.apply(Action::Quit);
    let status = status_line(&s, 120, 40);
    assert!(status.contains(" Traffic › Quit hexe? "), "{status}");
    assert!(
        !status.contains("^P"),
        "the dialog prints its own keys: {status}"
    );
}

/// QA-2737 (UX-01-06 beats UX-03-01): a toast of at most 48 cells shows
/// whole at 80 columns; the pane's hints give way to it and the anchors
/// take what it leaves (`Space menu` first).
#[test]
fn toasts_replace_hints() {
    let mut s = state();
    s.apply(Action::Copy);
    let status = status_line(&s, 80, 24);
    assert!(
        status.contains("Nothing selected · Ctrl+Q quits"),
        "{status}"
    );
    assert!(!status.contains('…'), "not cut: {status}");
    assert!(
        !status.contains("F8 mode") && !status.contains("/ filter"),
        "{status}"
    );
    assert!(status.contains("^G go to"), "an anchor stays: {status}");
    // With room for both the whole cluster keeps its place.
    let status = status_line(&s, 120, 40);
    assert!(
        status.contains("Nothing selected · Ctrl+Q quits")
            && status.trim_end().ends_with("^P palette · Space menu"),
        "{status}"
    );
}

#[test]
fn status_hints_are_clickable() {
    let s = state();
    let (screen, hits) = draw(&s, 120, 40);
    let status = screen.lines().last().unwrap_or_default();
    let col = status
        .find("^P palette")
        .map(|b| status[..b].chars().count());
    let Some(col) = col else {
        panic!("{status}");
    };
    assert_eq!(
        hits.hit(u16::try_from(col).unwrap_or(0), 39),
        Some(&HitTarget::Button(Box::new(Action::CommandPalette)))
    );
}

/// K4: the Oracle indicator shows only when configured, problems at
/// any width, and a click on it shows the status. Under the lens it keeps
/// its narrow form at every width (shell.md L12, QA-2738: intended).
#[test]
fn oracle_indicator_follows_health_and_is_clickable() {
    use crate::engine::OastHealth;
    let mut s = state();
    assert!(!status_line(&s, 200, 40).contains("OAST"));
    s.oast = OastHealth::Ok;
    for (w, h) in [(200, 40), (80, 24)] {
        assert!(!status_line(&s, w, h).contains("OAST"), "Ok hides at {w}");
    }
    s.oast = OastHealth::Unreachable {
        since: std::time::SystemTime::UNIX_EPOCH,
        error: "connection refused".into(),
        client: true,
    };
    for (w, h) in [(200u16, 40u16), (80, 24)] {
        let (screen, hits) = draw(&s, w, h);
        let status = screen.lines().last().unwrap_or_default();
        assert!(
            status.contains("Intercept off · OAST ✗") && !status.contains("unreachable"),
            "{w}: {status}"
        );
        let col = status
            .find("OAST ✗")
            .map(|b| status[..b].chars().count())
            .unwrap_or_else(|| panic!("{status}"));
        for dx in 0..6 {
            let x = u16::try_from(col + dx).unwrap_or(0);
            assert_eq!(
                hits.hit(x, h - 1),
                Some(&HitTarget::Button(Box::new(Action::Oast(
                    crate::action::OastCmd::Show
                )))),
                "{w}, cell {dx}: goes to Oracle"
            );
        }
    }
    s.apply(Action::OastShowStatus);
    let toast = status_line(&s, 120, 40);
    assert!(toast.contains("Oracle unreachable · retrying"), "{toast}");
}

#[test]
fn palette_shows_bindings_and_marks_kitty_chords() {
    let mut s = state();
    s.overlay = Some(Overlay::Palette(Palette {
        query: "go to recast".into(),
        selected: 0,
        ..Palette::default()
    }));
    let (screen, _) = draw(&s, 120, 40);
    assert!(screen.contains("Navigation: Go to Recast"), "{screen}");
    assert!(screen.contains("Alt+Shift+R"), "{screen}");
    assert!(screen.contains("Ctrl+Shift+R (kitty)"), "{screen}");
    s.enhanced_keyboard = true;
    let (screen, _) = draw(&s, 120, 40);
    assert!(!screen.contains("(kitty)"), "{screen}");
}

#[test]
fn palette_with_no_matches_says_so() {
    let mut s = state();
    s.overlay = Some(Overlay::Palette(Palette {
        query: "zzzz".into(),
        selected: 0,
        ..Palette::default()
    }));
    let (screen, _) = draw(&s, 80, 24);
    assert!(screen.contains("No matching actions"));
}

#[test]
fn overlays_cover_the_screen_with_a_backdrop() {
    let mut s = state();
    s.apply(Action::Quit);
    let (_, hits) = draw(&s, 80, 24);
    assert_eq!(hits.hit(0, 0), Some(&HitTarget::Backdrop));
    assert_eq!(hits.hit(79, 23), Some(&HitTarget::Backdrop));
}

#[test]
fn every_tool_renders_at_every_size_without_panicking() {
    let mut s = state();
    for tool in ToolId::ALL {
        let i = tool.index();
        s.apply(Action::SelectTab(TabId(i as u32)));
        for (w, h) in [
            (1, 1),
            (5, 3),
            (20, 8),
            (59, 15),
            (60, 16),
            (80, 24),
            (300, 80),
        ] {
            let _ = draw(&s, w, h);
        }
    }
    s.apply(Action::CommandPalette);
    for (w, h) in [(1, 1), (5, 3), (20, 8), (60, 16)] {
        let _ = draw(&s, w, h);
    }
    s.overlay = Some(Overlay::Palette(Palette {
        query: "x".repeat(500).into(),
        selected: 0,
        ..Palette::default()
    }));
    let _ = draw(&s, 60, 16);
    s.apply(Action::Cancel);
    s.apply(Action::Quit);
    for (w, h) in [(1, 1), (5, 3), (20, 8), (60, 16)] {
        let _ = draw(&s, w, h);
    }
}

#[test]
fn ellipsize_respects_width() {
    assert_eq!(ellipsize("hello", 10), "hello");
    assert_eq!(ellipsize("hello", 4), "hel…");
    assert_eq!(ellipsize("hello", 1), "…");
    assert_eq!(ellipsize("hello", 0), "");
    assert_eq!(ellipsize("日本語テキスト", 5), "日本…");
    assert_eq!(
        ellipsize("日本語テキスト", 6),
        "日本…",
        "no half a wide char"
    );
    // QA review: the linear rewrite counted a control char as 0 cells
    // where `width` counts 1, so this came back as "\u{7}…" (2 cells).
    assert_eq!(ellipsize("\u{7}a", 1), "…");
    for s in [
        "\u{7}\u{7}abc",
        "\u{a9}\u{fe0f}abc",
        "\u{2764}\u{fe0f}\u{2764}\u{fe0f}",
    ] {
        for max in 0..6 {
            let cut = ellipsize(s, max);
            assert!(width(&cut) <= max, "{s:?} at {max}: {cut:?}");
        }
    }
}

/// Strings mixing narrow, wide, zero-width, combining, emoji, ZWJ,
/// variation-selector, regional-indicator, control and Hangul-jamo chars.
fn tricky_text() -> impl proptest::strategy::Strategy<Value = String> {
    use proptest::prelude::*;
    proptest::collection::vec(
        prop_oneof![
            Just('a'),
            Just('日'),
            Just('\u{200b}'),
            Just('\u{301}'),
            Just('\u{fe0f}'),
            Just('\u{200d}'),
            Just('\u{2764}'),
            Just('\u{1f468}'),
            Just('\u{1f1e9}'),
            Just('\u{7}'),
            Just('\u{1100}'),
            Just('\u{1161}'),
        ],
        0..24,
    )
    .prop_map(|v| v.into_iter().collect::<String>())
}

proptest::proptest! {
    /// QA D1: the linear `ellipsize` never exceeds `max` cells (as `width`
    /// measures them, emoji/variation-selector/ZWJ sequences included),
    /// returns short text unchanged and otherwise a prefix plus `…`.
    #[test]
    fn ellipsize_fits_and_is_a_prefix(s in tricky_text(), max in 0u16..12) {
        use proptest::prelude::*;
        let cut = ellipsize(&s, max);
        prop_assert!(width(&cut) <= max, "{:?} -> {:?} ({} > {})", s, cut, width(&cut), max);
        if width(&s) <= max {
            prop_assert_eq!(&cut, &s);
        } else if max > 0 {
            let kept = cut.strip_suffix('…').unwrap_or_default();
            prop_assert!(s.starts_with(kept));
        }
    }
}

/// Code review (D1): a long run of zero-width characters used to make
/// `ellipsize` quadratic. 200k of them followed by text must be quick.
#[test]
fn ellipsize_is_linear_on_zero_width_runs() {
    let s = format!("{}{}", "\u{200b}".repeat(200_000), "x".repeat(100));
    let start = crate::testkit::cpu::Work::start();
    let cut = ellipsize(&s, 10);
    assert!(
        cut.ends_with("x…"),
        "{:?}",
        cut.chars().rev().take(3).collect::<String>()
    );
    assert!(
        start.cpu() < std::time::Duration::from_secs(2),
        "{:?}",
        start.cpu()
    );
}

/// J1: the help overlay over Proxy › HTTP history (its chain first).
#[test]
fn help_overlay_snapshots() {
    let mut s = state();
    s.apply(Action::Help);
    assert!(matches!(s.overlay, Some(Overlay::Help(_))));
    snapshot_both("help_history", &s);
    let (screen, _) = draw(&s, 80, 24);
    assert!(
        screen.contains("Here: global > proxy > history > list"),
        "{screen}"
    );
    // ST5: groups by node (the list region, then the table).
    assert!(screen.contains(" Traffic · Traffic list "), "{screen}");
    let status = screen.lines().last().unwrap_or_default().to_owned();
    assert!(
        status.contains(" Traffic › Keyboard shortcuts "),
        "{status}"
    );
    assert!(status.contains("Esc close · ^P palette"), "{status}");
}

/// J1: over the Recast request editor, filtered, kitty not negotiated:
/// the `(kitty)` chords are dimmed and the shadowed tool switch says what
/// it does here.
#[test]
fn help_overlay_filtered_over_recast() {
    let mut s = state();
    s.apply(Action::SwitchToRecast);
    s.apply(Action::RecastNewTab);
    s.apply(Action::Help);
    for c in "next".chars() {
        s.apply(Action::Key(crate::keymap::KeyChord::new(
            crate::keymap::Mods::NONE,
            crate::keymap::chord::Key::Char(c),
        )));
    }
    let (screen, _) = draw(&s, 120, 40);
    insta::assert_snapshot!("help_filtered_recast_120x40", screen);
    assert!(screen.contains("› next"), "{screen}");
    assert!(screen.contains("Ctrl+Shift+. (kitty)"), "{screen}");
    assert!(
        screen.contains("↳ Alt+. Ctrl+. (in Recast: Next Recast tab)"),
        "{screen}"
    );
    s.enhanced_keyboard = true;
    let (screen, _) = draw(&s, 120, 40);
    assert!(!screen.contains("(kitty)"), "{screen}");
}

/// J1: the help scrolls by keyboard and wheel within the last frame's
/// bounds, and a click outside closes it.
#[test]
fn help_overlay_scrolls_and_closes() {
    let mut s = state();
    s.apply(Action::Help);
    let (top, hits) = draw(&s, 80, 24);
    s.drawn(&hits);
    let Some(Overlay::Help(h)) = &s.overlay else {
        panic!("help is open");
    };
    assert!(h.max_scroll > 50, "{}", h.max_scroll);
    assert!(
        top.contains("↓ ") && top.contains(" more"),
        "cue in the border: {top}"
    );
    s.apply(Action::PageDown);
    let (paged, hits) = draw(&s, 80, 24);
    s.drawn(&hits);
    assert_ne!(top, paged);
    s.apply(Action::Key(crate::keymap::KeyChord::new(
        crate::keymap::Mods::NONE,
        crate::keymap::chord::Key::End,
    )));
    let (end, hits) = draw(&s, 80, 24);
    s.drawn(&hits);
    assert!(end.contains("Elsewhere") || end.contains("legend"), "{end}");
    // The wheel over the body scrolls; over the backdrop it does not.
    let at = |target| crate::action::MouseAt {
        column: 40,
        row: 10,
        target: Some(target),
        mods: crate::keymap::Mods::NONE,
    };
    s.apply(Action::Scroll {
        at: at(HitTarget::Overlay),
        dir: crate::action::ScrollDir::Up,
    });
    let Some(Overlay::Help(h)) = &s.overlay else {
        panic!("help is open");
    };
    assert_eq!(h.scroll, h.max_scroll - 3);
    assert_eq!(hits.hit(40, 10), Some(&HitTarget::Overlay));
    assert_eq!(hits.hit(0, 0), Some(&HitTarget::Backdrop));
    s.apply(Action::Click(at(HitTarget::Backdrop)));
    assert!(s.overlay.is_none());
    // `?` toggles: opens, then closes (through the palette chain it is
    // a typed key).
    s.apply(Action::Help);
    s.apply(Action::Key(crate::keymap::KeyChord::new(
        crate::keymap::Mods::NONE,
        crate::keymap::chord::Key::Char('?'),
    )));
    assert!(s.overlay.is_none());
}

/// J1: below the minimum size the help takes the whole screen and never
/// panics, at any size and filter.
#[test]
fn help_overlay_degrades_below_the_minimum() {
    let mut s = state();
    s.apply(Action::Help);
    let (screen, _) = draw(&s, 50, 12);
    insta::assert_snapshot!("help_too_small_50x12", screen);
    for (w, h) in [(1, 1), (5, 3), (20, 8), (59, 15), (60, 16), (300, 80)] {
        let _ = draw(&s, w, h);
    }
    s.overlay = Some(Overlay::Help(crate::help::Help {
        query: "x".repeat(200).into(),
        ..crate::help::Help::new()
    }));
    let (screen, _) = draw(&s, 60, 16);
    assert!(screen.contains("No keys match \"xxx"), "{screen}");
}

/// J1 (`theme.md` §9 #3): the help says why colours are off.
#[test]
fn help_overlay_notes_no_color() {
    let mut s = state();
    s.theme_inputs.env.no_color = true;
    let _ = s.rebuild_theme();
    s.overlay = Some(Overlay::Help(crate::help::Help {
        query: "colours".into(),
        ..crate::help::Help::new()
    }));
    let (screen, _) = draw(&s, 80, 24);
    assert!(
        screen.contains("Colours are off because NO_COLOR is set"),
        "{screen}"
    );
}

/// R13: a palette row bound only elsewhere shows that binding dimmed, and
/// ranks after the bound rows of its group; the two `Go to Recast` rows
/// are one.
#[test]
fn palette_shows_bindings_from_other_contexts_and_merges_go_to() {
    let mut s = state();
    s.apply(Action::CommandPalette);
    let Some(Overlay::Palette(p)) = &mut s.overlay else {
        panic!("palette is open");
    };
    p.query = "cast request".into();
    let (screen, _) = draw(&s, 120, 40);
    assert!(screen.contains("Ctrl+Space in Recast"), "{screen}");
    let Some(Overlay::Palette(p)) = &mut s.overlay else {
        panic!("palette is open");
    };
    p.query = "go to recast".into();
    let rows = p.entries();
    assert_eq!(
        rows.iter()
            .filter(|e| e.label.starts_with("Navigation: Go to Recast")
                && !e.label.contains("new item"))
            .count(),
        1
    );
    let (screen, _) = draw(&s, 120, 40);
    assert!(
        screen.contains("Alt+Shift+R  Ctrl+Shift+R (kitty)"),
        "{screen}"
    );
    // Within an empty-query group, rows with no key here come after the
    // bound ones: in Proxy, palette-only Restart proxy follows Comment.
    let Some(Overlay::Palette(p)) = &mut s.overlay else {
        panic!("palette is open");
    };
    p.query.clear();
    let rows = p.entries();
    let pos = |a: Action| rows.iter().position(|e| e.action == a);
    let restart = pos(Action::RestartProxy);
    let comment = pos(Action::History(crate::action::HistoryAction::Comment));
    assert!(
        comment < restart,
        "bound here first: {comment:?} {restart:?}"
    );
    // ST5: Traffic groups by node; the focused list's own rows lead
    // (the Space menu, then Peek).
    assert_eq!(rows[1].action, Action::View(crate::action::ViewCmd::Peek));
}

/// R13: the palette sits at body row 2 (screen row 3), moving down a few
/// rows only where its top or bottom border would run into a pane border.
#[test]
fn palette_is_anchored_near_the_top_off_pane_borders() {
    let mut s = state();
    s.apply(Action::CommandPalette);
    let (screen, _) = draw(&s, 80, 24);
    let row = screen.lines().nth(3).unwrap_or_default();
    assert!(row.contains("┏ Command palette"), "{row}");
    for tool in [ToolId::Proxy, ToolId::Recast, ToolId::Target, ToolId::Oast] {
        s.apply(Action::Cancel);
        s.apply(Action::SelectTab(tool.tab()));
        s.apply(Action::CommandPalette);
        for (w, h) in [(80, 24), (100, 30), (120, 40), (200, 60)] {
            let (screen, _) = draw(&s, w, h);
            let lines: Vec<&str> = screen.lines().collect();
            let top = lines
                .iter()
                .position(|l| l.contains("┏ Command palette"))
                .unwrap_or(0);
            assert!((3..=7).contains(&top), "{tool:?} {w}x{h}: {screen}");
            let bottom = lines
                .iter()
                .position(|l| l.contains("Enter run · Esc close ┛"))
                .unwrap_or(0);
            for y in [top, bottom] {
                let line = lines.get(y).copied().unwrap_or_default();
                assert!(
                    !line.contains("─┏") && !line.contains("─┗") && !line.contains("┛─"),
                    "{tool:?} {w}x{h} row {y}: {screen}"
                );
            }
        }
    }
}

fn with_project(name: &str) -> AppState {
    let mut s = state();
    s.project.name = name.to_owned();
    s.project.dir = Some(std::path::PathBuf::from(format!(
        "/home/u/.local/share/hexe/projects/{name}"
    )));
    s.home_dir = Some(std::path::PathBuf::from("/home/u"));
    s
}

/// `projects.md` §10 #9: the picker's own hints, no pinned palette (`^P`
/// closes it).
#[test]
fn picker_hints_read_pick_and_close() {
    let mut s = state();
    s.apply(Action::ProjectOpen);
    assert!(matches!(s.overlay, Some(Overlay::Projects(_))));
    let status = status_line(&s, 120, 40);
    assert!(
        status.trim_end().ends_with("Enter pick · Esc close"),
        "{status}"
    );
    assert!(!status.contains("^P"), "{status}");
    // V0 review #18: the picker's border names the project; the status bar
    // does not repeat it.
    let mut s = with_project("acme");
    s.apply(Action::ProjectOpen);
    for w in [80, 100, 120] {
        let (screen, _) = draw(&s, w, 30);
        assert!(screen.contains("now: acme"), "{screen}");
        let status = screen.lines().last().unwrap_or_default();
        assert!(!status.contains('◆'), "{w}: {status}");
    }
}

/// `projects.md` §7: the help header names the project and its directory.
#[test]
fn help_header_names_the_project() {
    let mut s = with_project("acme");
    s.apply(Action::Help);
    let (screen, _) = draw(&s, 80, 24);
    assert!(
        screen.contains("Project acme · ~/.local/share/hexe/projects/acme"),
        "{screen}"
    );
    assert!(screen.contains("Here: global > proxy"), "{screen}");
    // Narrow: the path keeps its end.
    s.project.dir = Some(std::path::PathBuf::from(
        "/home/u/work/clients/2026/engagements/hexe/projects/acme",
    ));
    let (screen, _) = draw(&s, 60, 16);
    assert!(screen.contains("Project acme · …"), "{screen}");
    assert!(screen.contains("projects/acme"), "{screen}");
}

/// `projects.md` §10 #13: the picker is anchored like the palette, off
/// pane borders, also at 60×16.
#[test]
fn picker_is_anchored_off_pane_borders() {
    let mut s = with_project("acme");
    s.apply(Action::ProjectOpen);
    for (w, h) in [(60, 16), (80, 24), (120, 40)] {
        let (screen, _) = draw(&s, w, h);
        let lines: Vec<&str> = screen.lines().collect();
        let top = lines
            .iter()
            .position(|l| l.contains("┏ Open project"))
            .unwrap_or(0);
        assert!((1..=7).contains(&top), "{w}x{h}: {screen}");
        let bottom = lines
            .iter()
            .skip(top)
            .position(|l| l.contains('┗'))
            .map_or(0, |i| i + top);
        for y in [top, bottom] {
            let line = lines.get(y).copied().unwrap_or_default();
            assert!(
                !line.contains("─┏") && !line.contains("─┗") && !line.contains("┛─"),
                "{w}x{h} row {y}: {screen}"
            );
        }
    }
}

/// `projects.md` §10 #14: `switch` and `workspace` find Open project….
#[test]
fn palette_keywords_find_open_project() {
    for q in ["switch", "workspace", "switch project"] {
        let p = Palette {
            query: q.into(),
            ..Palette::default()
        };
        assert_eq!(p.selected_action(), Some(Action::ProjectOpen), "{q}");
    }
}

/// C5 UX #2: the switch reads "on cast"; "send" still finds it.
#[test]
fn palette_keywords_find_fix_content_length_on_cast() {
    for q in ["fix content-length on send", "length on send"] {
        let p = Palette {
            query: q.into(),
            ..Palette::default()
        };
        assert_eq!(
            p.selected_action(),
            Some(Action::RecastAutoContentLength),
            "{q}"
        );
    }
}

/// Characters of `screen` that must never be drawn raw (bidi overrides,
/// zero-width, controls other than the line breaks `draw` adds).
fn hidden_chars(screen: &str) -> Vec<char> {
    screen
        .chars()
        .filter(|c| *c != '\n' && hexe_core::http::display::is_hidden_char(*c))
        .collect()
}

/// QA J1: a hostile project name and directory (bidi override, escape
/// sequence, zero-width, combining, wide characters) and a keymap.toml
/// chord on a bidi character never reach the screen raw, in the help, the
/// palette, the status bar or the tab bar, at any size.
#[test]
fn hostile_project_name_and_key_labels_are_drawn_clean() {
    let mut km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let file = match crate::keymap::KeymapFile::parse(
        "[global]\n\"app.help\" = [\"\u{202E}\", \"f1\"]\n\"app.palette\" = [\"ctrl+p\", \"alt+\u{200B}\"]\n",
    ) {
        Ok(f) => f,
        Err(e) => panic!("{e}"),
    };
    if let Err(e) = km.merge(&file) {
        panic!("{e}");
    }
    let mut s = AppState::new(km);
    let evil = "ac\u{202E}me\u{1b}[31m\u{200B}e\u{301}漢字🦀\u{7}";
    s.project.name = evil.to_owned();
    s.project.dir = Some(std::path::PathBuf::from(format!("/srv/{evil}/{evil}")));
    s.home_dir = Some(std::path::PathBuf::from("/home/u"));
    let sizes = [
        (0, 0),
        (1, 1),
        (2, 2),
        (10, 4),
        (30, 8),
        (59, 15),
        (60, 16),
        (61, 17),
        (80, 24),
        (99, 30),
        (101, 31),
        (120, 40),
        (250, 70),
    ];
    for tool in [ToolId::Extensions, ToolId::Proxy, ToolId::Recast] {
        s.overlay = None;
        s.apply(Action::SelectTab(tool.tab()));
        for overlay in [None, Some(Action::Help), Some(Action::CommandPalette)] {
            s.overlay = None;
            if let Some(a) = overlay.clone() {
                s.apply(a);
            }
            for (w, h) in sizes {
                let (screen, _) = draw(&s, w, h);
                assert!(
                    hidden_chars(&screen).is_empty(),
                    "{tool:?} {overlay:?} {w}x{h}: {:?}\n{screen}",
                    hidden_chars(&screen)
                );
            }
        }
    }
    // The bidi chord is still listed, by code point.
    s.overlay = None;
    s.apply(Action::Help);
    let Some(Overlay::Help(h)) = &mut s.overlay else {
        panic!("help is open");
    };
    h.query = "keyboard shortcuts".into();
    let (screen, _) = draw(&s, 120, 40);
    assert!(screen.contains("U+202E"), "{screen}");
}

/// QA J1: hostile text typed or pasted into the help and palette filters
/// is dropped, not drawn.
#[test]
fn filters_drop_bidi_and_zero_width_input() {
    let mut s = state();
    s.apply(Action::Help);
    s.apply(Action::Paste("se\u{202E}nd\u{200B}\u{1b}".into()));
    let Some(Overlay::Help(h)) = &s.overlay else {
        panic!("help is open");
    };
    assert_eq!(h.query, "send");
    let (screen, _) = draw(&s, 80, 24);
    assert!(hidden_chars(&screen).is_empty(), "{screen}");
    s.overlay = None;
    s.apply(Action::CommandPalette);
    s.apply(Action::Paste("qu\u{2066}it\u{FEFF}".into()));
    let Some(Overlay::Palette(p)) = &s.overlay else {
        panic!("palette is open");
    };
    assert_eq!(p.query, "quit");
}

/// QA J1: the palette and the project picker sit at body row 2 or up to
/// four rows lower, fit on the screen, and keep off horizontal pane
/// borders, over every tool at many sizes.
#[test]
fn palette_anchor_holds_at_many_sizes() {
    let mut s = with_project("acme");
    let mut collisions = Vec::new();
    for tool in ToolId::ALL {
        for (open, title) in [
            (Action::CommandPalette, "┏ Command palette"),
            (Action::ProjectOpen, "┏ Open project"),
        ] {
            s.overlay = None;
            s.apply(Action::SelectTab(tool.tab()));
            s.apply(open.clone());
            for w in [60, 67, 79, 80, 92, 100, 113, 120, 160, 200] {
                for h in [16, 17, 19, 24, 31, 40, 60] {
                    let (screen, _) = draw(&s, w, h);
                    let lines: Vec<&str> = screen.lines().collect();
                    let Some(top) = lines.iter().position(|l| l.contains(title)) else {
                        panic!("{tool:?} {w}x{h}: no {title}\n{screen}");
                    };
                    // The overlay's own bottom-left corner: the `┗` in the
                    // column of its `┏` (a focused pane has one too).
                    let col = lines
                        .get(top)
                        .and_then(|l| l.chars().position(|c| c == '┏'))
                        .unwrap_or(0);
                    let bottom = lines
                        .iter()
                        .skip(top + 1)
                        .position(|l| l.chars().nth(col) == Some('┗'))
                        .map(|i| i + top + 1);
                    let Some(bottom) = bottom else {
                        panic!("{tool:?} {w}x{h}: {title} has no bottom\n{screen}");
                    };
                    // QA-81: at every size the tab bar (top row) and the
                    // status bar (bottom row) stay visible — the overlay
                    // never grows over them, even at the 60x16 minimum.
                    assert!(top >= 1, "{tool:?} {w}x{h}: covers the tab bar\n{screen}");
                    assert!(
                        bottom + 1 < lines.len(),
                        "{tool:?} {w}x{h}: covers the status bar\n{screen}"
                    );
                    // With room, it anchors at body row 2 to 6.
                    if h >= 24 {
                        assert!((3..=7).contains(&top), "{tool:?} {w}x{h}: {screen}");
                    }
                    for y in [top, bottom] {
                        let line = lines.get(y).copied().unwrap_or_default();
                        if line.contains("─┏") || line.contains("─┗") || line.contains("┛─")
                        {
                            collisions.push(format!("{tool:?} {title} {w}x{h} row {y}"));
                        }
                    }
                }
            }
        }
    }
    assert!(collisions.is_empty(), "{collisions:#?}");
}

/// J1 UX review #1: with a query, a run at a word start beats scattered
/// letters, then bound here beats bound elsewhere beats unbound. `rec` in
/// Proxy finds Send to Recast and Go to Recast first.
#[test]
fn palette_query_ranks_bound_here_first() {
    let mut s = state();
    s.apply(Action::SelectTab(ToolId::Proxy.tab()));
    s.apply(Action::CommandPalette);
    for c in "rec".chars() {
        s.apply(Action::Key(crate::keymap::KeyChord::new(
            crate::keymap::Mods::NONE,
            crate::keymap::chord::Key::Char(c),
        )));
    }
    let Some(Overlay::Palette(p)) = &s.overlay else {
        panic!("palette is open");
    };
    let rows = p.entries();
    let top: Vec<&Action> = rows.iter().take(3).map(|e| &e.action).collect();
    assert!(top.contains(&&Action::SendToRecast), "{top:?}");
    assert!(
        top.contains(&&Action::SelectTab(ToolId::Recast.tab())),
        "{top:?}"
    );
    // Bound-elsewhere rows (`… in Recast`) come before unbound ones of
    // the same match tier.
    let elsewhere = rows
        .iter()
        .position(|e| p.bound_elsewhere.contains(e.action.id()));
    // A merged row (`Go to Recast`: the unbound `tab.select.3` with the
    // bound Go to Recast chord) counts as bound.
    let unbound_row =
        |a: &Action| p.unbound_here.contains(a.id()) && !p.bound_elsewhere.contains(a.id());
    let unbound = rows
        .iter()
        .position(|e| unbound_row(&e.action) && e.also.as_ref().is_none_or(unbound_row));
    assert!(
        elsewhere.is_some() && elsewhere < unbound,
        "{elsewhere:?} {unbound:?}"
    );
}

/// J1 UX review #2: over the Recast request editor the first screen is
/// Recast's own keys (`Cast request`), not the caret keys.
#[test]
fn help_over_recast_starts_with_recast() {
    let mut s = state();
    s.apply(Action::SwitchToRecast);
    s.apply(Action::RecastNewTab);
    s.apply(Action::Help);
    let (screen, _) = draw(&s, 80, 24);
    insta::assert_snapshot!("help_recast_80x24", screen);
    assert!(screen.contains("Cast request"), "{screen}");
    assert!(screen.contains(" Here: global > recast"), "{screen}");
}

/// J1 UX review #6: the help's bottom border never sits on a pane's
/// bottom border row.
#[test]
fn help_bottom_border_keeps_off_pane_borders() {
    let mut s = state();
    for tool in [
        ToolId::Proxy,
        ToolId::Recast,
        ToolId::Target,
        ToolId::Extensions,
    ] {
        s.overlay = None;
        s.apply(Action::SelectTab(tool.tab()));
        s.apply(Action::Help);
        for (w, h) in [(80, 24), (110, 30), (120, 40), (160, 50), (200, 60)] {
            let (screen, _) = draw(&s, w, h);
            let line = screen
                .lines()
                .find(|l| l.contains('┗'))
                .unwrap_or_default()
                .to_owned();
            assert!(
                !line.contains("─┗") && !line.contains("┛─"),
                "{tool:?} {w}x{h}: {screen}"
            );
        }
    }
}

/// J1 UX review #8: a click on a help row does nothing and keeps it open.
#[test]
fn a_click_in_the_help_body_keeps_it_open() {
    let mut s = state();
    s.apply(Action::Help);
    let (_, hits) = draw(&s, 80, 24);
    for (x, y) in [(10, 6), (40, 10), (70, 20)] {
        let target = hits.hit(x, y).cloned();
        assert_eq!(target, Some(HitTarget::Overlay), "{x},{y}");
        let at = crate::action::MouseAt {
            column: x,
            row: y,
            target,
            mods: crate::keymap::Mods::NONE,
        };
        for click in [
            Action::Click(at.clone()),
            Action::DoubleClick(at.clone()),
            Action::TripleClick(at),
        ] {
            s.apply(click);
            assert!(matches!(s.overlay, Some(Overlay::Help(_))), "{x},{y}");
        }
    }
}

/// J1 UX review #7 (`projects.md` J1 review): the status-bar project item
/// at 100×30 over a free pane, its absence at 80×24, and the help header
/// with a project.
#[test]
fn project_status_item_and_help_header_snapshots() {
    let mut s = with_project("acme");
    s.apply(Action::SelectTab(ToolId::Settings.tab()));
    let (screen, _) = draw(&s, 100, 30);
    insta::assert_snapshot!("project_status_settings_100x30", screen);
    let status = screen.lines().last().unwrap_or_default().to_owned();
    assert!(status.contains("│ ◆ acme "), "{status}");
    // 80×24 over HTTP history: only the leading tool hints fit (M9b added
    // `. pivot`), so the name takes the leftover room beside them without
    // costing a hint (QA-68).
    s.apply(Action::SelectTab(ToolId::Proxy.tab()));
    let (screen, _) = draw(&s, 80, 24);
    insta::assert_snapshot!("project_status_history_80x24", screen);
    assert!(screen.contains('◆'), "{screen}");
    s.apply(Action::Help);
    let (screen, _) = draw(&s, 80, 24);
    insta::assert_snapshot!("help_header_project_80x24", screen);
    assert!(screen.contains(" Project acme · ~/"), "{screen}");
}

/// H3 UX #8: `diff` finds Scry's compare, step and send actions.
#[test]
fn palette_keyword_diff_finds_scry() {
    use crate::action::ScryCmd;
    use hexe_core::compare::Mode;
    let p = Palette {
        query: "diff".into(),
        ..Palette::default()
    };
    let found: Vec<Action> = p.entries().into_iter().map(|e| e.action).collect();
    for a in [
        Action::Scry(ScryCmd::Compare(Mode::Words)),
        Action::Scry(ScryCmd::Compare(Mode::Bytes)),
        Action::Scry(ScryCmd::NextDiff),
        Action::Scry(ScryCmd::PrevDiff),
        Action::SendToScry,
        Action::SendResponseToScry,
    ] {
        assert!(found.contains(&a), "{a:?} not in {found:?}");
    }
}

/// Playtest E4: counts are exact below 10,000 and compact from there, with
/// a dot and one decimal below 100 of a unit.
#[test]
fn compact_counts_are_exact_below_ten_thousand_and_short_above() {
    use super::compact_count as c;
    for (n, want) in [
        (0, "0"),
        (7, "7"),
        (999, "999"),
        (1_000, "1000"),
        (9_999, "9999"),
        (10_000, "10.0k"),
        (10_049, "10.0k"),
        (10_100, "10.1k"),
        (12_345, "12.3k"),
        (99_900, "99.9k"),
        (100_000, "100k"),
        (123_456, "123k"),
        (1_000_000, "1.0M"),
        (1_234_567, "1.2M"),
        (10_000_000, "10.0M"),
        (100_000_000, "100M"),
        (1_000_000_000, "1.0B"),
        (1_000_000_000_000, "1.0T"),
        (999_000_000_000_000, "999T"),
        (1_000_000_000_000_000, "1000T"),
    ] {
        assert_eq!(c(n), want, "{n}");
    }
    // The largest count there is still has a form.
    assert_eq!(c(u64::MAX), "18446744T");
}

/// Playtest E4: a count is cut off, never rounded, so it never reads
/// higher than it is and never crosses into the next unit early (no
/// `100.0k`, no `1000k`, no `1.0M` one short of a million).
#[test]
fn compact_counts_truncate_and_never_cross_a_unit_early() {
    use super::compact_count as c;
    assert_eq!(c(10_099), "10.0k");
    assert_eq!(c(99_949), "99.9k");
    assert_eq!(c(99_950), "99.9k", "rounding would say 100.0k");
    assert_eq!(c(99_999), "99.9k");
    assert_eq!(c(999_499), "999k");
    assert_eq!(c(999_999), "999k", "rounding would say 1000k");
    assert_eq!(c(9_999_999), "9.9M");
    assert_eq!(c(99_999_999), "99.9M");
    assert_eq!(c(999_999_999), "999M");
    assert_eq!(c(999_999_999_999), "999B");
    // Never longer than five cells below 1,000 T, and never above the
    // real number: the shown value times its unit is at most `n`.
    for n in (0..2_000_000u64).step_by(7919).chain([u64::from(u32::MAX)]) {
        let s = c(n);
        assert!(s.len() <= 5, "{n} -> {s}");
        let (num, unit) = match s.chars().last() {
            Some('k') => (&s[..s.len() - 1], 1_000.0),
            Some('M') => (&s[..s.len() - 1], 1_000_000.0),
            Some('B') => (&s[..s.len() - 1], 1_000_000_000.0),
            _ => (s.as_str(), 1.0),
        };
        let shown: f64 = num.parse().expect("a number");
        assert!(shown * unit <= n as f64 + 0.5, "{n} -> {s}");
    }
}

/// Playtest E4: a position keeps the row's own number exact.
#[test]
fn a_position_keeps_the_row_exact_and_compacts_the_total() {
    assert_eq!(super::position(3, 20), "3/20");
    assert_eq!(super::position(12_345, 23_456), "12345/23.4k");
}
