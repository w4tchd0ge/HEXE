//! U6: the Space menu (shell.md L11, L24; mock 7 of the lens-shell brief)
//! and the `go to id…` prompt through the whole UI — snapshots at 80×24,
//! 120×40, 160×45 (with the rail) and 60×16 in three colour depths,
//! keyboard and mouse for every group, the keymap guards (the contexts whose
//! local `space` wins, unique `[leader]` letters, every row a palette
//! action once), the Act group against the context menu, stacking and the
//! status line's pinned `Space menu` hint.

use super::quick_menu::{parse_go_to_id, QuickKind};
use super::Shell;
use crate::action::Action;
use crate::app::{AppState, Overlay};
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
    let mut s = lens(state_with(""));
    s.tools[ToolId::Recast.index()] = Box::new(crate::tools::recast::tests::tab_with_response());
    s.apply(Action::SwitchToRecast);
    app(s, 80, 24)
}

fn is_space(app: &App) -> bool {
    matches!(&app.state.overlay, Some(Overlay::Quick(q)) if q.kind == QuickKind::Space)
}

fn chord(s: &str) -> KeyChord {
    match s.parse() {
        Ok(c) => c,
        Err(e) => panic!("{s}: {e}"),
    }
}

fn last_line(app: &App) -> String {
    app.screen().lines().last().unwrap_or_default().to_owned()
}

fn selected_id(app: &App) -> Option<i64> {
    match app
        .state
        .active_tool()
        .and_then(|t| crate::tools::sources_of(t).graph_node())
        .and_then(|e| e.to_node())
    {
        Some(hexe_core::graph::NodeId::Request(id)) => Some(id.0),
        _ => None,
    }
}

// ---- snapshots ---------------------------------------------------------------

#[test]
fn space_menu_snapshots() {
    let mut a = traffic(80, 24);
    a.keys("space");
    assert!(is_space(&a), "{}", a.screen());
    insta::assert_snapshot!("space_menu_lens_80x24", a.screen());
    insta::assert_snapshot!("space_menu_lens_80x24_styled", a.styled());
    insta::assert_snapshot!("space_menu_lens_80x24_c16", a.styled_at(Depth::C16));
    insta::assert_snapshot!("space_menu_lens_80x24_none", a.styled_at(Depth::None));
    a.resize(120, 40);
    assert!(is_space(&a), "resizing keeps it open");
    insta::assert_snapshot!("space_menu_lens_120x40", a.screen());
    a.resize(160, 45);
    insta::assert_snapshot!("space_menu_lens_160x45", a.screen());
    a.resize(60, 16);
    insta::assert_snapshot!("space_menu_lens_60x16", a.screen());
    insta::assert_snapshot!("space_menu_lens_60x16_none", a.styled_at(Depth::None));
    // Too small: hidden, and back (still open) when the terminal grows.
    a.resize(50, 12);
    assert!(!a.screen().contains("━ Space ━"));
    a.resize(80, 24);
    assert!(is_space(&a));
}

#[test]
fn the_go_to_id_prompt_snapshots() {
    let mut a = traffic(80, 24);
    a.keys("space g");
    assert!(matches!(a.state.overlay, Some(Overlay::GoToId(_))));
    a.type_text("abc");
    a.keys("enter");
    insta::assert_snapshot!("go_to_id_80x24", a.screen());
    insta::assert_snapshot!("go_to_id_80x24_none", a.styled_at(Depth::None));
}

#[test]
fn the_menu_sits_where_mock_7_puts_it() {
    let a = {
        let mut a = traffic(80, 24);
        a.keys("space");
        a
    };
    let screen = a.screen();
    let lines: Vec<&str> = screen.lines().collect();
    // 1 edge + 1 titles + 13 rows above the status line: the App column
    // is the tallest since UX-01-05 (`modes…` first, then Traffic's own
    // Scry rows under a heading).
    let top = lines
        .iter()
        .position(|l| l.starts_with("━ Space ━"))
        .unwrap_or_else(|| panic!("{screen}"));
    // UX-03-02: one more (Traffic's `peek`); UX-03-08 #8: and `projects…`.
    // TAGS: and `tag…`.
    assert_eq!(top, 24 - 1 - 18, "{screen}");
    assert!(lines[top].ends_with('━'), "the edge runs the whole width");
    let titles = lines[top + 1];
    for (title, x) in [("Go", 2), ("Act on #19", 22), ("Find", 42), ("App", 62)] {
        let at = titles
            .find(title)
            .unwrap_or_else(|| panic!("{title}: {titles}"));
        assert_eq!(titles[..at].chars().count(), x, "{title}: {titles}");
    }
    assert!(lines[top + 2].starts_with("  Traffic"), "{screen}");
    // U6 review: the cursor starts on the selection's first verb.
    assert!(lines[top + 2].contains("▸ recast"), "{screen}");
    assert!(lines[top + 2].contains("/ filter"));
    // UX-01-05: the App column starts with `modes…`, then `bench`.
    assert!(lines[top + 2].contains("modes…"), "{screen}");
    assert!(lines[top + 3].contains("bench"), "{screen}");
    assert!(lines[top + 4].contains(". pivot"), "{screen}");
    assert!(lines[top + 6].contains(", settings"), "{screen}");
    let status = lines[23];
    assert!(
        status.starts_with(" Traffic › Space │ Intercept off"),
        "{status}"
    );
    assert!(
        status.trim_end().ends_with("letter run · Esc close"),
        "{status}"
    );
}

// ---- keyboard ------------------------------------------------------------------

#[test]
fn space_opens_it_from_the_traffic_list_and_a_letter_runs_a_row() {
    let mut a = traffic(80, 24);
    assert!(!a.chain().iter().any(|c| c.is_text_entry()));
    a.keys("space f");
    assert!(!is_space(&a));
    assert_eq!(a.active(), ToolId::Findings);
    // Space, Esc and the alternate close it; an unbound key is ignored.
    let mut a = traffic(80, 24);
    a.keys("space space");
    assert!(!is_space(&a), "space closes it");
    a.keys("space esc");
    assert!(!is_space(&a));
    a.keys("alt+; alt+;");
    assert!(!is_space(&a));
    a.keys("space z");
    assert!(is_space(&a), "z runs nothing");
    assert_eq!(a.active(), ToolId::Proxy);
    // `r` sends the selected row to Recast (a tab opens there, nothing is
    // sent, the list stays shown).
    let bench = a.state.bench_total();
    a.keys("r");
    assert!(!is_space(&a));
    assert_eq!(a.active(), ToolId::Proxy);
    assert_eq!(a.state.bench_total(), bench + 1, "a Recast tab opened");
}

/// CQ-17: on a Traffic row `cast a check…` and `pipe to shell…` (verbs that
/// work on a message's text) answered `not here`, in the menu not even
/// that: the 25-cell column had no room beside the name. They now say what
/// to do, on the row (short forms where it is narrow) and in the toast.
#[test]
fn a_selection_verb_on_a_request_row_says_to_open_the_message_cq17() {
    use super::quick_menu::OPEN_MESSAGE;
    let mut a = traffic(120, 40);
    a.keys("space");
    let menu = a.state.quick_rows(QuickKind::Space);
    for name in ["cast a check…", "pipe to shell…"] {
        let row = menu.rows.iter().find(|r| r.name == name);
        assert_eq!(
            row.and_then(|r| r.disabled.as_deref()),
            Some(OPEN_MESSAGE),
            "{name}"
        );
    }
    // No row of a request's menu is left with the bare `not here`.
    let bare: Vec<&str> = menu
        .rows
        .iter()
        .filter(|r| r.disabled.as_deref() == Some("not here"))
        .map(|r| r.name.as_str())
        .collect();
    assert!(bare.is_empty(), "{bare:?}");
    // On the rows: a reason beside each (the name gives way for it).
    let screen = a.screen();
    let line = |needle: &str| {
        screen
            .lines()
            .find(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("no {needle}:\n{screen}"))
            .to_owned()
    };
    // Two cells apart at least, or name and reason read as one phrase.
    assert!(
        line("cast check").contains("cast check  on text"),
        "{screen}"
    );
    assert!(line("pipe…").contains("  on text"), "{screen}");
    // The narrowest column still has a word: the name's shortest form.
    let mut narrow = traffic(80, 24);
    narrow.keys("space");
    let screen = narrow.screen();
    assert!(screen.contains("z cast…  on text"), "{screen}");
    assert!(screen.contains("v pipe…  on text"), "{screen}");
    // Their letters say why and the menu stays open.
    for (key, name) in [("z", "cast a check…"), ("v", "pipe to shell…")] {
        a.keys(key);
        assert!(is_space(&a), "{key} runs nothing");
        assert_eq!(a.toast(), format!("{name} · {OPEN_MESSAGE}"));
        assert!(!a.toast().contains("not here"));
    }
    assert_eq!(
        super::quick_menu::space_short_reason(OPEN_MESSAGE),
        Some("on text")
    );
    insta::assert_snapshot!("space_menu_lens_120x40_request_row_reasons", a.screen());
}

/// CQ-17: with a message pane focused the selection verbs run from the
/// menu (reached by Tab and Enter here), and the one a response leaves out
/// says `requests only`, never `open the message first` or `not here`.
#[test]
fn in_a_message_pane_the_selection_verbs_run_or_say_requests_only_cq17() {
    use super::quick_menu::OPEN_MESSAGE;
    let reasons = |a: &App| -> Vec<(String, Option<String>)> {
        a.state
            .quick_rows(QuickKind::Space)
            .rows
            .iter()
            .filter(|r| r.column == 1)
            .map(|r| (r.name.clone(), r.disabled.clone()))
            .collect()
    };
    let reason = |rows: &[(String, Option<String>)], name: &str| {
        rows.iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("no {name}: {rows:?}"))
            .1
            .clone()
    };
    // The request pane: Tab from the list.
    let mut a = traffic(120, 40);
    a.keys("tab");
    assert!(
        a.state.tool_chain().contains(&Context::Editor),
        "{:?}",
        a.state.tool_chain()
    );
    a.keys("alt+;");
    assert!(is_space(&a), "{}", a.screen());
    let rows = reasons(&a);
    assert_eq!(reason(&rows, "cast a check…"), None, "{rows:?}");
    assert_eq!(reason(&rows, "pipe to shell…"), None, "{rows:?}");
    for (name, why) in &rows {
        assert_ne!(why.as_deref(), Some(OPEN_MESSAGE), "{name}");
        assert_ne!(why.as_deref(), Some("not here"), "{name}");
    }
    // Walk to `pipe to shell…` with Tab and run it with Enter.
    let menu = a.state.quick_rows(QuickKind::Space);
    let at = |a: &App| match &a.state.overlay {
        Some(Overlay::Quick(q)) => q
            .selected
            .and_then(|i| menu.rows.get(i))
            .map(|r| r.name.clone()),
        _ => None,
    };
    for _ in 0..menu.rows.len() {
        if at(&a).as_deref() == Some("pipe to shell…") {
            break;
        }
        a.keys("tab");
    }
    assert_eq!(at(&a).as_deref(), Some("pipe to shell…"));
    a.keys("enter");
    assert!(!is_space(&a), "the row ran: {}", a.screen());
    assert!(
        !a.toast().contains("open the message first"),
        "{}",
        a.toast()
    );
    a.keys("esc");
    // The response pane: Quick Cast is for requests.
    let mut a = traffic(120, 40);
    a.keys("tab tab");
    assert!(
        a.state.tool_chain().contains(&Context::Editor),
        "{:?}",
        a.state.tool_chain()
    );
    a.keys("alt+;");
    assert!(is_space(&a), "{}", a.screen());
    let rows = reasons(&a);
    assert_eq!(
        reason(&rows, "cast a check…").as_deref(),
        Some(crate::verbs::REQUEST_ONLY),
        "{rows:?}"
    );
    assert_eq!(reason(&rows, "pipe to shell…"), None, "{rows:?}");
    for (name, why) in &rows {
        assert_ne!(why.as_deref(), Some(OPEN_MESSAGE), "{name}");
    }
    // Its letter says why and the menu stays (Tab passes a disabled row).
    a.keys("z");
    assert!(is_space(&a));
    assert_eq!(
        a.toast(),
        format!("cast a check… · {}", crate::verbs::REQUEST_ONLY)
    );
}

#[test]
fn tab_arrows_and_enter_walk_the_four_groups() {
    let mut a = traffic(80, 24);
    a.keys("space");
    let menu = a.state.quick_rows(QuickKind::Space);
    let sel = |a: &App| match &a.state.overlay {
        Some(Overlay::Quick(q)) => q.selected,
        _ => None,
    };
    let name = |i: Option<usize>| i.and_then(|i| menu.rows.get(i)).map(|r| r.name.clone());
    // U6 review: with a row selected the cursor starts on its first verb.
    assert_eq!(name(sel(&a)).as_deref(), Some("recast"));
    a.keys("left");
    assert_eq!(name(sel(&a)).as_deref(), Some("Traffic"));
    a.keys("right");
    assert_eq!(name(sel(&a)).as_deref(), Some("recast"));
    // UX-01-05: the App column starts with `modes…` and ends with the
    // shown tool's own rows (Traffic's Scry pair).
    a.keys("right right");
    assert_eq!(name(sel(&a)).as_deref(), Some("modes…"));
    a.keys("right");
    assert_eq!(name(sel(&a)).as_deref(), Some("Traffic"), "wraps");
    a.keys("left down");
    assert_eq!(name(sel(&a)).as_deref(), Some("bench"));
    a.keys("end");
    assert_eq!(name(sel(&a)).as_deref(), Some("compare with A"));
    a.keys("home down down enter");
    assert!(!is_space(&a));
    assert_eq!(a.active(), ToolId::Target, "Map");
}

#[tokio::test]
async fn in_a_request_editor_space_types_and_the_alternate_opens_it() {
    let mut a = recast();
    assert!(a.chain().contains(&Context::Editor), "{:?}", a.chain());
    let text = |a: &App| {
        a.state
            .active_tool()
            .and_then(|t| t.focused_editor())
            .map(|e| e.editor.message().as_bytes().to_vec())
            .unwrap_or_default()
    };
    let before = text(&a);
    a.keys("space");
    assert!(!is_space(&a));
    assert_eq!(text(&a).len(), before.len() + 1, "a space was typed");
    a.keys("alt+;");
    assert!(is_space(&a));
    let typed = text(&a);
    a.keys("esc");
    assert_eq!(text(&a), typed, "the menu changed no byte");
    assert!(a.chain().contains(&Context::Editor), "focus came back");
    // The status line names the alternate there.
    assert!(
        last_line(&a).trim_end().ends_with("M-; menu"),
        "{}",
        last_line(&a)
    );
}

#[test]
fn a_rebound_letter_moves_the_highlight_and_help_shows_it() {
    let s = lens(state_with("[leader]\n\"lens.held\" = \"z\"\n"));
    let mut a = app(s, 80, 24);
    a.keys("space");
    assert!(a.screen().contains("z Held"), "{}", a.screen());
    a.keys("h");
    assert!(is_space(&a), "h is no longer bound");
    a.keys("z");
    assert!(!is_space(&a));
    let groups = crate::help::groups(&a.state.help_source());
    let group = groups
        .iter()
        .find(|g| g.title == "Space menu")
        .unwrap_or_else(|| panic!("no Space menu group"));
    let row = group
        .rows
        .iter()
        .find(|r| r.title == "Go to Held")
        .unwrap_or_else(|| panic!("no Held row"));
    assert!(row.keys.iter().any(|k| k.label == "z"), "{:?}", row.keys);
    // `e` is a letter of `Held`: highlighted inside the name, no key cell.
    let s = lens(state_with(
        "[leader]\n\"lens.held\" = \"e\"\n\"extensions.show\" = []\n",
    ));
    let mut a = app(s, 80, 24);
    a.keys("space");
    assert!(!a.screen().contains("e Held"), "{}", a.screen());
    let menu = a.state.quick_rows(QuickKind::Space);
    let held = menu.rows.iter().find(|r| r.name == "Held");
    assert_eq!(held.and_then(|r| r.key), Some(chord("e")));
}

#[test]
fn with_no_colour_and_16_colours_the_letters_stay_marked() {
    let mut a = traffic(80, 24);
    a.keys("space");
    let menu = a.state.quick_rows(QuickKind::Space);
    // A disabled row keeps only the underline (`ui::quick_menu`), so only
    // the rows that can run are counted (Quick Cast is `not here` on a
    // Traffic row, P0.1).
    let keyed = menu
        .rows
        .iter()
        .filter(|r| r.key.is_some() && r.disabled.is_none())
        .count();
    for depth in [Depth::None, Depth::C16] {
        let text = a.styled_at(depth);
        let buf = a.buffer().clone();
        let mut found = 0;
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                if buf[(x, y)]
                    .modifier
                    .contains(ratatui::style::Modifier::BOLD | ratatui::style::Modifier::UNDERLINED)
                {
                    found += 1;
                }
            }
        }
        assert!(found >= keyed, "{depth:?}: {found} for {keyed}\n{text}");
    }
}

// ---- the keymap ----------------------------------------------------------------

/// What bare `space` does in a context of its own (keybindings.md §3.9,
/// C24; shell.md L11 "As built (U6)").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Space {
    /// The context binds `leader.open` to `space`.
    Opens,
    /// Its own `space` wins, keeping this action.
    Local(&'static str),
    /// Text entry: `space` types; only the alternate opens the menu.
    Types,
    /// An outer level (a tool, `[global]`, `[list]`) or a modal overlay:
    /// binds no `space`, so the inner context decides (`[list]` must not:
    /// it is innermost in the scope, settings-field and canary chains).
    Unbound,
}

/// Every context's rule, as an exhaustive `match`: a new context does not
/// compile until it is decided here.
fn space_rule(c: Context) -> Space {
    use Context as C;
    match c {
        C::History
        | C::WebSockets
        | C::Sitemap
        | C::Services
        | C::Credentials
        | C::Interactions
        | C::Payloads
        | C::Results
        | C::FindingList
        | C::FindingDetail
        | C::Jobs
        | C::Extensions
        | C::CanaryHits
        | C::Scanner
        | C::Scry
        | C::CastSettings
        | C::Rail
        // The inbox of the Apprentice lens is a list like any other (AP3).
        | C::ApprenticeInbox
        // The Map lens's tree and card (U8).
        | C::MapTree
        | C::MapCard
        // The recipe view's step rows (TX-T8), a list like any other.
        | C::TransmuterSteps
        // A plugin view's own table (TV4, QA-2541): hexe's key in it, which
        // a plugin's suggestion cannot take (`keymap::plugin::HOST_KEYS`).
        | C::PluginView(_)
        // In the menu `space` closes it.
        | C::Leader => Space::Opens,
        C::ScopeRules => Space::Local("target.rule.toggle"),
        C::ServiceUrls => Space::Local("target.urls.mark"),
        C::SettingsFields => Space::Local("settings.toggle"),
        C::CanaryList => Space::Local("canary.toggle_active"),
        C::Insertion => Space::Local("insertion.open"),
        C::MarkRows => Space::Local("mark.toggle"),
        C::Editor
        | C::EditorVim
        | C::TextInput
        | C::Palette
        | C::ApprenticePrompt
        // The recipe view's argument form and Operations search (TX-T8).
        | C::TransmuterArgs
        | C::TransmuterCatalog => Space::Types,
        // HEXE's browser's keys (BX3): remote, in no chain of this window.
        C::Browser | C::BrowserMenu => Space::Unbound,
        // Tool levels: `space` is the inner pane's to decide (the Held
        // queue, Ritual's attack list, Target's contents and Graph read the
        // alternate; L11 "As built (U6)").
        C::Global
        | C::Proxy
        | C::Recast
        | C::Replay
        | C::Ritual
        | C::Oracle
        | C::Target
        | C::Transmuter
        | C::TransmuterRecipe
        | C::Logger
        | C::Findings
        | C::Settings
        | C::Canary
        // Beside the fields whose `space` toggles.
        | C::SettingsSections
        // A toggle strip with its own keys.
        | C::CanaryForms
        // Recast's group dialog: `space` flips the focused choice (Q3).
        | C::RecastGroup
        | C::WsMessage
        | C::List
        | C::Menu
        // The Scry overlay: a modal with its own keys, no `space`.
        | C::ScryOverlay
        // The findings menu under the stats bar: its own keys, no `space`.
        | C::FindingsMenu
        | C::Apprentice
        // The Tier-3 run panel (AT9): its own keys, the alternate opens it.
        | C::ApprenticeRun
        | C::GoMenu
        | C::ModeMenu
        // The tutorial's Look steps bind `tutorial.next` only (Q6).
        | C::Tutorial
        // A live tip binds nothing by default (Q8).
        | C::Tip
        | C::Resize => Space::Unbound,
    }
}

#[test]
fn local_space_bindings_win_and_text_entry_never_opens_it() {
    let km = keymap_with("");
    let space = chord("space");
    // Each context on its own binds what its rule says.
    for c in Context::ALL {
        let got = km.lookup(&[c], &space).map(Action::id);
        match space_rule(c) {
            Space::Opens => assert_eq!(got, Some("leader.open"), "{c:?}"),
            Space::Local(kept) => assert_eq!(got, Some(kept), "{c:?}"),
            Space::Types | Space::Unbound => {
                assert_ne!(got, Some("leader.open"), "{c:?}");
            }
        }
    }
    // Every chain the UI produces: text entry types, the innermost local
    // `space` wins, else a context that opens it does.
    for chain in crate::keymap::KNOWN_CHAINS {
        let got = km.lookup(chain, &space).map(Action::id);
        let typing = chain.first().is_some_and(|c| c.is_text_entry());
        let decided = chain
            .iter()
            .map(|c| space_rule(*c))
            .find(|r| matches!(r, Space::Opens | Space::Local(_)));
        match decided {
            _ if typing => assert_ne!(got, Some("leader.open"), "{chain:?}"),
            Some(Space::Local(kept)) => assert_eq!(got, Some(kept), "{chain:?}"),
            Some(_) => assert_eq!(got, Some("leader.open"), "{chain:?}"),
            None => assert_ne!(got, Some("leader.open"), "{chain:?}"),
        }
        // The alternate reaches it everywhere, text entry included.
        assert_eq!(
            km.lookup(chain, &chord("alt+;")).map(Action::id),
            Some("leader.open"),
            "{chain:?}"
        );
    }
    // The list-like panes U5/Q4/Q5 added open it with bare space.
    for chain in [
        &[Context::List, Context::History, Context::Proxy][..],
        &[Context::List, Context::History, Context::Logger],
        &[Context::List, Context::WebSockets, Context::Proxy],
        &[Context::List, Context::Sitemap, Context::Target],
        &[Context::List, Context::Services, Context::Target],
        &[Context::List, Context::FindingList, Context::Findings],
        &[Context::List, Context::Scanner],
        &[Context::List, Context::Jobs],
        &[Context::List, Context::Rail],
        &[Context::CastSettings, Context::Recast],
    ] {
        assert_eq!(
            km.lookup(chain, &space).map(Action::id),
            Some("leader.open"),
            "{chain:?}"
        );
    }
}

/// The focused rail (lenses and the bench, U5) opens the Space menu with
/// bare `space`, and its status line names that chord.
#[test]
fn the_focused_rail_opens_it_with_bare_space() {
    let mut a = traffic(160, 45);
    a.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    a.act(Action::Shell(super::quick_menu::ShellCmd::RailFocus));
    a.settle();
    assert!(a.state.rail_focused());
    assert_eq!(a.chain(), vec![Context::List, Context::Rail]);
    let last = last_line(&a);
    assert!(last.trim_end().ends_with("Space menu"), "{last}");
    a.keys("space");
    assert!(is_space(&a), "{}", a.screen());
}

#[test]
fn every_row_is_a_palette_action_once_and_letters_are_unique() {
    let all = Action::all();
    let s = state_with("");
    let menu = s.quick_rows(QuickKind::Space);
    let mut keys = Vec::new();
    let mut seen = Vec::new();
    for row in &menu.rows {
        assert_eq!(
            all.iter().filter(|a| **a == row.action).count(),
            1,
            "{}: in the palette once",
            row.name
        );
        assert!(!seen.contains(&row.action), "{}: twice", row.name);
        seen.push(row.action.clone());
        // P0.2: `variables…` waits for a free letter (keybindings.md
        // section 3.11: all 26 are taken in `[leader]`).
        // UX-01-02 / UX-01-05: `views…` and `modes…` likewise.
        if matches!(
            row.action,
            Action::VarsShow
                | Action::Jump(_)
                | Action::HooksShow
                | Action::ViewMenu
                | Action::Shell(crate::shell::quick_menu::ShellCmd::ModeMenu)
                // UX-03-08 #8: `projects…` waits for a letter too.
                | Action::Shell(crate::shell::quick_menu::ShellCmd::Projects)
        ) || crate::tools::SCRY_SPACE_ROWS
            .iter()
            .any(|(a, _)| *a == row.action)
            // UX-03-02: the peek and the view switch (letter-less);
            // UX-03-08 #5: Recast's `tab…`.
            || matches!(
                row.action,
                Action::View(_) | Action::RecastTabMenu | Action::Tag(_)
            )
            // Playtest E2: `last 5 minutes` and `newest 500` (letter-less).
            || matches!(
                row.action,
                Action::History(crate::tools::proxy::actions::HistoryAction::Filter(
                    crate::tools::proxy::actions::FilterToggle::Since
                        | crate::tools::proxy::actions::FilterToggle::Last
                ))
            )
        {
            assert!(row.key.is_none(), "{} has a letter now", row.name);
            continue;
        }
        let key = row.key.unwrap_or_else(|| panic!("{}: no key", row.name));
        assert!(!keys.contains(&key), "{key} twice");
        keys.push(key);
    }
    assert_eq!(menu.columns(), 4);
    // The keymap check reports no conflict in `[leader]`.
    let km = keymap_with("");
    let issues = km.check(crate::keymap::KNOWN_CHAINS);
    assert!(
        !issues
            .iter()
            .any(|i| i.severity() == crate::keymap::Severity::Error),
        "{issues:#?}"
    );
    // The Go letters follow the navigation menu's.
    let go = [
        "lens.traffic",
        "lens.held",
        "lens.map",
        "findings.show",
        "lens.signals",
        "lens.jobs",
        "apprentice.show",
    ];
    for id in go {
        let Some(action) = Action::from_id(id) else {
            panic!("{id}");
        };
        assert_eq!(
            km.declared(Context::Leader, &action),
            km.declared(Context::GoMenu, &action),
            "{id}"
        );
    }
}

// ---- the Act group ---------------------------------------------------------------

/// Every Act row the selection's context menu also offers is enabled
/// exactly when that menu's row is, with the same reason.
fn assert_act_matches_the_menu(s: &AppState) {
    let menu = s.quick_rows(QuickKind::Space);
    let source = s.selection_menu();
    for row in menu.rows.iter().filter(|r| r.column == 1) {
        if let Some(item) = source.as_ref().and_then(|m| m.item(&row.action)) {
            assert_eq!(
                row.disabled.as_deref(),
                item.disabled,
                "{}: {:?}",
                row.name,
                item
            );
        } else if !matches!(
            row.action,
            Action::Insertion(_) | Action::Shell(super::quick_menu::ShellCmd::CopyAs)
        ) {
            assert!(
                row.disabled.is_some(),
                "{} offered but not in the menu",
                row.name
            );
        }
    }
}

#[test]
fn the_act_group_follows_the_context_menu_of_a_history_row() {
    let s = lens(state_with(""));
    let menu = s.quick_rows(QuickKind::Space);
    assert_eq!(menu.headings.get(1).map(String::as_str), Some("Act on #19"));
    assert_act_matches_the_menu(&s);
    let enabled = |name: &str| {
        menu.rows
            .iter()
            .find(|r| r.name == name)
            .is_some_and(|r| r.enabled())
    };
    for name in [
        "recast",
        "ritual",
        "compare with…",
        "transmute…",
        "copy as…",
    ] {
        assert!(enabled(name), "{name}");
    }
}

#[test]
fn the_act_group_on_a_host_and_a_finding_shows_reasons() {
    let mut s = lens(state_with(""));
    s.tools[ToolId::Target.index()] =
        Box::new(crate::tools::target::tests::services_host_selected());
    s.active = ToolId::Target.tab();
    // U8 (`map.md` §6): under the lens a host is a Map row; its Act group
    // is the Map's verbs, the request verbs are not drawn.
    let mut a = app(s, 80, 24);
    let menu = a.state.quick_rows(QuickKind::Space);
    let title = menu.headings.get(1).cloned().unwrap_or_default();
    assert!(title.starts_with("Act on "), "{title}");
    assert_ne!(title, "Act · nothing selected");
    assert_act_matches_the_menu(&a.state);
    let names: Vec<&str> = menu
        .rows
        .iter()
        .filter(|r| r.column == 1)
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(names, ["include", "exclude", "run ▸", "in Traffic"]);
    // A host has no Run ▸ (its services do): disabled with the reason.
    let run = menu.rows.iter().find(|r| r.name == "run ▸");
    assert_eq!(
        run.and_then(|r| r.disabled.as_deref()),
        Some("for a scanned service")
    );
    a.keys("space");
    insta::assert_snapshot!("space_menu_act_host_80x24", a.screen());

    let mut s = lens(state_with(""));
    s.tools[ToolId::Findings.index()] = Box::new(crate::tools::findings::tests::sample_loaded());
    s.active = ToolId::Findings.tab();
    let menu = s.quick_rows(QuickKind::Space);
    let title = menu.headings.get(1).cloned().unwrap_or_default();
    assert!(title.starts_with("Act on finding"), "{title}");
    assert_act_matches_the_menu(&s);
    // A disabled row toasts its reason and keeps the menu open.
    let mut a = app(s, 80, 24);
    a.keys("space");
    let menu = a.state.quick_rows(QuickKind::Space);
    if let Some(row) = menu.rows.iter().find(|r| r.column == 1 && !r.enabled()) {
        let toasts = a.toasts_shown();
        a.act(row.action.clone());
        assert!(is_space(&a), "a disabled row stays");
        assert!(a.toasts_shown() > toasts);
    }
}

#[test]
fn with_nothing_selected_the_act_group_says_so() {
    let mut s = lens(AppState::new(keymap_with("")));
    s.tools[ToolId::Proxy.index()] = Box::new(crate::tools::proxy::tests::twenty_rows());
    let menu = s.quick_rows(QuickKind::Space);
    assert_eq!(
        menu.headings.get(1).map(String::as_str),
        Some("Act · nothing selected")
    );
    assert!(menu
        .rows
        .iter()
        .filter(|r| r.column == 1)
        .all(|r| r.disabled.is_some()));
}

// ---- Find: go to id… -------------------------------------------------------------

#[test]
fn go_to_id_selects_the_row_or_says_why_not() {
    let mut a = traffic(80, 24);
    // Newest first (playtest B3): the second row from the top is #19.
    assert_eq!(selected_id(&a), Some(19));
    a.keys("space g");
    assert!(matches!(a.state.overlay, Some(Overlay::GoToId(_))));
    assert!(
        last_line(&a).starts_with(" Traffic › Go to id │"),
        "{}",
        last_line(&a)
    );
    a.type_text("#7");
    a.keys("enter");
    assert_eq!(a.state.overlay, None, "found: closed");
    assert_eq!(selected_id(&a), Some(7));
    // Not a number, too large, not in the filter: the prompt stays and says why.
    for (typed, why) in [
        ("abc", "not a number"),
        ("99999999999999999999999", "no id is that large"),
        // CQ-8: with the way to widen the filter.
        (
            "50",
            "#50 is not in the current filter · palette: Clear history filters",
        ),
        ("", "type a request id"),
    ] {
        a.keys("space g");
        a.type_text(typed);
        a.keys("enter");
        match &a.state.overlay {
            Some(Overlay::GoToId(p)) => assert_eq!(p.error.as_deref(), Some(why), "{typed}"),
            other => panic!("{typed}: {other:?}"),
        }
        assert!(a.screen().contains(why), "{}", a.screen());
        a.keys("esc");
        assert_eq!(a.state.overlay, None);
        assert_eq!(selected_id(&a), Some(7), "{typed}: the selection stays");
    }
    // Outside Traffic the row is disabled with its reason.
    let mut s = lens(state_with(""));
    s.active = ToolId::Findings.tab();
    let menu = s.quick_rows(QuickKind::Space);
    let row = menu.rows.iter().find(|r| r.name == "go to id…");
    assert_eq!(row.and_then(|r| r.disabled.as_deref()), Some("in Traffic"));
}

#[test]
fn go_to_id_from_another_tool_goes_to_traffic_and_asks() {
    // CQ-8 (c): from Ritual or Recast the palette's `Go to id` only said
    // `Go to id · works in Traffic`.
    let mut s = lens(state_with(""));
    s.active = ToolId::Ritual.tab();
    let mut a = app(s, 80, 24);
    assert_eq!(a.state.active, ToolId::Ritual.tab());
    a.state
        .apply(Action::Shell(super::quick_menu::ShellCmd::GoToId));
    a.settle();
    assert_eq!(a.state.active, ToolId::Proxy.tab(), "it went to Traffic");
    assert!(matches!(a.state.overlay, Some(Overlay::GoToId(_))));
    assert!(
        last_line(&a).starts_with(" Traffic › Go to id │"),
        "{}",
        last_line(&a)
    );
    assert!(a.state.toast.is_none(), "no refusal");
    a.type_text("7");
    a.keys("enter");
    assert_eq!(a.state.overlay, None);
    assert_eq!(selected_id(&a), Some(7));
}

#[test]
fn parse_go_to_id_takes_hash_and_blanks_and_refuses_the_rest() {
    assert_eq!(parse_go_to_id(" 11 "), Ok(11));
    assert_eq!(parse_go_to_id("#11"), Ok(11));
    assert_eq!(parse_go_to_id("# 11"), Ok(11));
    assert_eq!(parse_go_to_id("0"), Err("ids start at 1"));
    assert_eq!(parse_go_to_id("-3"), Err("not a number"));
    assert_eq!(parse_go_to_id("1e3"), Err("not a number"));
    assert_eq!(parse_go_to_id("١٢"), Err("not a number"));
    assert_eq!(parse_go_to_id(&"9".repeat(40)), Err("no id is that large"));
    assert_eq!(parse_go_to_id(""), Err("type a request id"));
}

#[test]
fn search_bodies_opens_the_filter_with_body_search_on() {
    let mut a = traffic(80, 24);
    a.keys("space ;");
    assert!(a.chain().contains(&Context::TextInput), "{:?}", a.chain());
    assert!(
        a.screen()
            .lines()
            .nth(a.below_bar(1))
            .unwrap_or_default()
            .contains("bodies:"),
        "{}",
        a.screen()
    );
}

// ---- mouse ---------------------------------------------------------------------

#[test]
fn a_click_runs_a_row_hover_marks_it_and_a_click_outside_closes() {
    let mut a = traffic(80, 24);
    a.keys("space");
    let (x, y) = a.find_text("Findings");
    a.hover(x + 1, y);
    a.click(x + 1, y);
    assert!(!is_space(&a));
    assert_eq!(a.active(), ToolId::Findings);
    // A click outside closes it and never reaches the list.
    let mut a = traffic(80, 24);
    a.keys("space");
    a.click(10, 3);
    assert!(!is_space(&a));
    assert_eq!(selected_id(&a), Some(19), "the click was swallowed");
    // `Esc close` in the status line closes it; each group runs by click.
    a.keys("space");
    let (x, y) = a.find_text("Esc close");
    // UX-03-01: the row just changed under the pointer; it settles.
    a.tick(700);
    a.click(x + 1, y);
    assert!(!is_space(&a));
    for (label, done) in [
        ("go to id…", "goto"),
        ("palette", "palette"),
        ("settings", "settings"),
    ] {
        let mut a = traffic(80, 24);
        a.keys("space");
        let (x, y) = a.find_text(label);
        a.click(x + 1, y);
        match done {
            "goto" => assert!(matches!(a.state.overlay, Some(Overlay::GoToId(_)))),
            "palette" => assert!(matches!(a.state.overlay, Some(Overlay::Palette(_)))),
            _ => assert_eq!(a.active(), ToolId::Settings),
        }
    }
    // The Act group: `recast` by click (a tab opens, nothing is sent).
    let mut a = traffic(80, 24);
    a.keys("space");
    let bench = a.state.bench_total();
    let (x, y) = a.find_text("recast");
    a.click(x + 1, y);
    assert!(!is_space(&a));
    assert_eq!(a.state.bench_total(), bench + 1);
    // The status line's `Space menu` opens it.
    let mut a = traffic(80, 24);
    let (x, y) = a.find_text("Space menu");
    a.click(x + 1, y);
    assert!(is_space(&a));
}

// ---- stacking and safety -------------------------------------------------------

#[test]
fn it_stacks_over_the_apprentice_window_and_its_keys_never_approve() {
    let mut a = traffic(160, 45);
    a.act(Action::Apprentice(crate::apprentice::ApprenticeCmd::Toggle));
    assert!(matches!(a.state.overlay, Some(Overlay::Apprentice(_))));
    a.keys("alt+;");
    assert!(is_space(&a));
    assert!(a.state.apprentice.beneath.is_some(), "the window waits");
    // In `[leader]` the window's approve / deny letters are Space rows or
    // nothing: the chain holds no `[apprentice]` context.
    assert_eq!(a.chain(), vec![Context::Leader]);
    let km = keymap_with("");
    for k in ["y", "n", "enter"] {
        let got = km.lookup(&a.chain(), &chord(k)).map(Action::id);
        assert!(
            !got.is_some_and(|id| id.starts_with("apprentice.send")),
            "{k}: {got:?}"
        );
    }
    a.keys("esc");
    assert!(matches!(a.state.overlay, Some(Overlay::Apprentice(_))));
}

#[tokio::test]
async fn not_over_a_dialog_nor_in_insertion_mode_but_in_mark_rows() {
    let mut a = traffic(80, 24);
    a.keys("ctrl+q alt+;");
    assert!(matches!(a.state.overlay, Some(Overlay::Dialog(_))));
    a.keys("esc");
    // Mark rows: space marks, the alternate opens it on the marked set.
    a.keys("f8 m");
    assert!(a.state.mode.is_some());
    a.keys("space");
    assert!(!is_space(&a), "space marks in the mode");
    a.keys("alt+;");
    assert!(is_space(&a));
    let menu = a.state.quick_rows(QuickKind::Space);
    assert_eq!(
        menu.headings.get(1).map(String::as_str),
        Some("Act on 1 marked")
    );
    let recast = menu.rows.iter().find(|r| r.name == "recast");
    assert_eq!(
        recast.and_then(|r| r.disabled.as_deref()),
        Some("acts on one row")
    );
    a.keys("esc esc");
    // Insertion points: refused with a toast.
    let mut r = recast_editor_in_insertion();
    let toasts = r.toasts_shown();
    r.keys("alt+;");
    assert!(!is_space(&r));
    assert!(r.toasts_shown() > toasts);
}

fn recast_editor_in_insertion() -> App {
    let mut a = recast();
    a.keys("f9");
    assert!(a.state.insertion.is_some(), "insertion mode is on");
    a
}

// ---- the status line ------------------------------------------------------------

#[tokio::test]
async fn the_pinned_tail_names_the_first_deliverable_chord() {
    // UX-02-03: the fixed cluster `^G go to · ^P palette · Space menu`
    // ends the line from 64 columns; below, `^G go to` alone.
    for w in [60, 80, 120, 160] {
        let a = traffic(w, 24);
        let last = last_line(&a);
        let trimmed = last.trim_end();
        if w < 64 {
            assert!(trimmed.ends_with("^G go to"), "{w}: {last}");
        } else {
            assert!(
                trimmed.ends_with("^G go to · ^P palette · Space menu"),
                "{w}: {last}"
            );
        }
        // QA-2757: `F8 mode` only takes the room the list's own hints
        // leave (none at these widths); the give-way table checks it.
    }
    // An editor, a field and an opened exchange read the alternate.
    let a = recast();
    assert!(
        last_line(&a).trim_end().ends_with("M-; menu"),
        "{}",
        last_line(&a)
    );
    let mut a = traffic(120, 40);
    a.keys("/");
    assert!(
        last_line(&a).trim_end().ends_with("M-; menu"),
        "{}",
        last_line(&a)
    );
    let mut a = traffic(80, 24);
    a.keys("enter");
    let last = last_line(&a);
    assert!(last.trim_end().ends_with(" menu"), "{last}");
    // A context whose own space wins reads the alternate too.
    let mut a = traffic(80, 24);
    a.keys("f8 m");
    let last = last_line(&a);
    assert!(!last.contains("Space menu"), "{last}");
}

// ---- the give-way order (L12, U6 × U5) -------------------------------------------

/// The scenarios of the give-way table, built at `w × h`.
fn give_way_case(name: &str, w: u16, h: u16) -> App {
    match name {
        "traffic list" => traffic(w, h),
        "opened exchange" => {
            let mut a = traffic(w, h);
            a.keys("enter");
            a.settle();
            a
        }
        "recast request" => {
            let mut s = lens(state_with(""));
            s.tools[ToolId::Recast.index()] =
                Box::new(crate::tools::recast::tests::tab_with_response());
            s.apply(Action::SwitchToRecast);
            app(s, w, h)
        }
        "scope (own space)" => {
            let mut s = lens(state_with(""));
            s.active = ToolId::Target.tab();
            let mut a = app(s, w, h);
            a.act(Action::Target(crate::action::TargetCmd::ShowScope));
            a.settle();
            a
        }
        "text input" => {
            let mut a = traffic(w, h);
            a.keys("/");
            a.settle();
            a
        }
        "mark rows" => {
            let mut a = traffic(w, h);
            a.keys("f8 m");
            a.settle();
            a
        }
        "apprentice window" => {
            let mut a = traffic(w, h);
            a.act(Action::Apprentice(crate::apprentice::ApprenticeCmd::Toggle));
            a.settle();
            a
        }
        "apprentice lens" => {
            let mut a = traffic(w, h);
            a.act(crate::shell::lens::Lens::Apprentice.go_action());
            a.settle();
            a
        }
        other => panic!("{other}"),
    }
}

/// The hints of a status line: what follows the last double space, split
/// at ` · `.
fn hint_segments(line: &str) -> Vec<String> {
    line.trim_end()
        .rsplit("  ")
        .next()
        .unwrap_or_default()
        .trim()
        .split(" · ")
        .map(str::to_owned)
        .collect()
}

/// True for a hint of the pinned tail or a kept one.
fn is_tail(seg: &str) -> bool {
    seg == "^G go to"
        || seg == "^P palette"
        || seg.ends_with(" menu")
        || seg == "Esc back"
        || seg == "Esc leave"
        || seg == "Esc hide"
}

/// L12, decided at the U6 merge (U6 review: no bare keys): at
/// 60/80/100/120/160 columns the pane's primary action (a mode's verb), the
/// position and intercept state never drop, and no hint is drawn without
/// its verb: the editor segment and the left segment give way first, then
/// `^P palette`, then the menu hint, whole; `^G go to · F8 mode` follow the
/// primary action and give way before it; the other hints drop from the
/// lowest priority up (each narrower row is a prefix of the wider one).
#[tokio::test]
async fn the_status_line_gives_way_in_one_order() {
    const CASES: &[(&str, &str, &str)] = &[
        // name, primary action, left segment
        ("traffic list", "Enter open", "/20"),
        ("opened exchange", "^R recast", "/20"),
        ("recast request", "^Space cast", "Recast"),
        ("scope (own space)", "a include", "Intercept"),
        ("text input", "Enter", "Intercept"),
        ("mark rows", "Space mark", "Mark rows"),
        ("apprentice window", "", "Apprentice"),
        ("apprentice lens", "window", "Apprentice"),
    ];
    let sizes = [(60u16, 16u16), (80, 24), (100, 30), (120, 40), (160, 45)];
    let mut table = String::new();
    for (name, primary, left) in CASES {
        let mut wider: Option<Vec<String>> = None;
        let mut widest: Option<usize> = None;
        for (w, h) in sizes.iter().rev() {
            let a = give_way_case(name, *w, *h);
            let line = last_line(&a);
            table.push_str(&format!("{name:>18} {w:>3} │{}\n", line.trim_end()));
            assert!(line.contains(left), "{name} {w}: {line}");
            assert!(line.contains("Intercept off"), "{name} {w}: {line}");
            // The primary action (in a mode, the mode's verb) drops last.
            if !primary.is_empty() {
                assert!(
                    line.contains(primary),
                    "{name} {w}: primary dropped: {line}"
                );
            }
            let segs = hint_segments(&line);
            // U6 review: a hint is never a bare key.
            assert!(
                segs.iter().all(|s| s.trim().contains(' ')),
                "{name} {w}: a bare key: {line}"
            );
            if *name != "apprentice window" {
                let tail = segs.last().map(String::as_str).unwrap_or_default();
                assert!(is_tail(tail), "{name} {w}: tail dropped: {line}");
            }
            // UX-02-03: below 100 columns the fixed anchor cluster leaves
            // `Esc back` no room; the exchange line's `‹ back` is the way
            // out there (always drawn, clickable).
            if *name == "opened exchange" && *w >= 100 {
                assert!(line.contains("Esc back"), "{name} {w}: {line}");
            }
            let body: Vec<String> = segs.iter().filter(|s| !is_tail(s)).cloned().collect();
            // Hints keep their places: a narrower row is the wider one with
            // hints taken out (unless the pane's hint set changed, as the
            // list's at 100 columns).
            if let Some(wide) = wider
                .as_ref()
                .filter(|v| body.iter().all(|b| v.contains(b)))
            {
                let mut it = wide.iter();
                assert!(
                    body.iter().all(|b| it.any(|x| x == b)),
                    "{name} {w}: {body:?} is not in the order of {wide:?}"
                );
            }
            // UX-02-03 (ux-loop iter 2): `^G go to` is in the fixed anchor
            // cluster. QA-2757 (ST0.b1): the pane's own hints take the free
            // room before `F8 mode`, so `F8 mode` shows only while no pane
            // hint of the wider row has given way.
            let nav = |s: &String| s == "F8 mode";
            let navs = body.iter().filter(|s| nav(s)).count();
            let _ = &mut widest;
            if let (1, Some(wide)) = (navs, wider.as_ref()) {
                let lost: Vec<&String> = wide
                    .iter()
                    .filter(|s| !nav(s) && *s != "^Q quit" && !body.contains(s))
                    .collect();
                assert!(
                    lost.is_empty() || *name == "mark rows" || *name == "apprentice window",
                    "{name} {w}: F8 mode kept while {lost:?} gave way: {body:?}"
                );
            }
            wider = Some(body);
        }
    }
    insta::assert_snapshot!("status_give_way_table", table);
}

/// A U10 case of [`the_status_line_at_60_and_200_columns`].
fn edge_case(name: &str, w: u16, h: u16) -> App {
    let mut s = lens(state_with(""));
    match name {
        "recast" => {
            s.tools[ToolId::Recast.index()] =
                Box::new(crate::tools::recast::tests::tab_with_response());
            s.active = ToolId::Recast.tab();
        }
        "ritual" => {
            s.tools[ToolId::Ritual.index()] =
                Box::new(crate::tools::ritual::tests::results_with_response());
            s.active = ToolId::Ritual.tab();
        }
        "settings" => s.active = ToolId::Settings.tab(),
        _ => s.active = ToolId::Extensions.tab(),
    }
    app(s, w, h)
}

/// ST0 (U10): the status line at 60 and 200 columns for Recast, Ritual,
/// Settings and Extensions. Nothing is cut and no hint is a bare key; at
/// 200 the anchors `^P palette` and the menu hint are there, at 60 the
/// cluster is `^G go to` alone (UX-02-03).
#[tokio::test]
async fn the_status_line_at_60_and_200_columns() {
    let mut table = String::new();
    for name in ["recast", "ritual", "settings", "extensions"] {
        for (w, h) in [(60u16, 16u16), (200, 60)] {
            let a = edge_case(name, w, h);
            let line = last_line(&a);
            table.push_str(&format!("{name:>10} {w:>3} │{}\n", line.trim_end()));
            assert!(line.contains("Intercept off"), "{name} {w}: {line}");
            assert!(!line.contains('…'), "{name} {w}: cut: {line}");
            let segs = hint_segments(&line);
            assert!(
                segs.iter().all(|s| s.trim().contains(' ')),
                "{name} {w}: a bare key: {line}"
            );
            assert!(line.ends_with(' '), "{name} {w}: no right margin: {line:?}");
            if w >= 200 {
                assert!(line.contains("^P palette"), "{name} {w}: {line}");
                assert!(
                    segs.last().is_some_and(|s| s.ends_with(" menu")),
                    "{name} {w}: {line}"
                );
            } else {
                assert!(line.contains("^G go to"), "{name} {w}: {line}");
            }
        }
    }
    insta::assert_snapshot!("status_line_60_and_200", table);
}

/// U6 × U5: the Act group names the focused selection in the rail │ list │
/// exchange layout, with the exchange column focused, and in an opened
/// exchange (the same row each time, its verbs enabled).
#[test]
fn the_act_group_follows_the_selection_in_the_u5_layouts() {
    for (w, h) in [(160u16, 45u16), (120, 40), (80, 24)] {
        let mut a = traffic(w, h);
        let id = selected_id(&a).unwrap_or_else(|| panic!("{w}: a row is selected"));
        let want = format!("Act on #{id}");
        let title = |a: &App| {
            a.state
                .quick_rows(QuickKind::Space)
                .headings
                .get(1)
                .cloned()
                .unwrap_or_default()
        };
        let recast_on = |a: &App| {
            a.state
                .quick_rows(QuickKind::Space)
                .rows
                .iter()
                .any(|r| r.name == "recast" && r.enabled())
        };
        assert_eq!(title(&a), want, "{w}: the list");
        assert!(recast_on(&a), "{w}: the list");
        if w >= 100 {
            // The exchange column beside the list.
            a.keys("tab");
            assert_eq!(title(&a), want, "{w}: the exchange column");
            assert!(recast_on(&a), "{w}: the exchange column");
            a.keys("shift+tab");
        }
        // An opened exchange.
        a.keys("enter");
        a.settle();
        assert_eq!(title(&a), want, "{w}: the opened exchange");
        assert!(recast_on(&a), "{w}: the opened exchange");
        a.keys("alt+;");
        assert!(is_space(&a), "{w}");
        assert!(a.screen().contains(&want), "{w}\n{}", a.screen());
    }
}
