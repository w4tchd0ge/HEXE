//! E3 tests: the menu model (keyboard, mnemonics, submenus, disabled
//! rows), the mouse through the real input path (press highlights,
//! release runs, hover highlights (E5), a press outside closes), right-click
//! semantics, conversions on a selection, and snapshots at 80×24 and
//! 120×40 including the screen edges.

use hexe_core::http::{HttpMessage, Span};
use hexe_core::net::{Scheme, Target};

use super::*;
use crate::app::{AppState, Overlay};
use crate::clipboard::{Clipboard, Env};
use crate::config::{ClipboardBackend, ClipboardConfig};
use crate::editor::{EditorOptions, EditorOutcome, Rejection};
use crate::keymap::{KeyChord, Keymap, Mods};
use crate::testkit::{assert_screen, App};
use crate::tools::proxy::actions::InterceptCmd;
use crate::tools::tab::TabId;
use crate::tools::{AppRequest, ToolId};

/// Panics unless every item of `menu` (submenus included) is a palette
/// action (interaction spec section 8).
pub(crate) fn assert_in_palette(menu: &Menu) {
    let all = Action::all();
    for a in menu.actions() {
        // Per-service action rows (S3): the palette reaches them through
        // "Run action on service…", which opens this same submenu.
        // S6: the same rows' credential submenus, likewise.
        if matches!(
            a,
            Action::Target(
                crate::tools::target::actions::TargetCmd::RunEntry(_)
                    | crate::tools::target::actions::TargetCmd::RunEntryWith(..)
                    | crate::tools::target::actions::TargetCmd::RunWordlist(_)
                    | crate::tools::target::actions::TargetCmd::RunResume
                    // L9: per-profile rows of `Rescan host ▸`; the palette's
                    // "Scan with nmap…" offers the same profiles.
                    | crate::tools::target::actions::TargetCmd::RescanHost(_)
            )
        ) {
            continue;
        }
        // A Settings value menu's choices (J5): the palette reaches them
        // through "Edit setting", which opens this same menu.
        if matches!(
            a,
            Action::Settings(crate::tools::settings::actions::SettingsCmd::MenuPick(_))
        ) {
            continue;
        }
        // Plugin-contributed context-menu items (I2): declared at runtime by
        // a loaded plugin, reached only from the context menu, never bound.
        // Quick Cast's check rows (P0.1): the palette reaches them through
        // "Quick Cast", which opens this same menu.
        if matches!(a, Action::QuickCastRun { .. }) {
            continue;
        }
        // The Hooks menu's toggle rows (P0.3): the palette reaches them
        // through "Hooks…", which opens this same menu.
        if matches!(a, Action::HookToggle { .. }) {
            continue;
        }
        // Held's rows carry the message or the kind they are about; the
        // palette's Forward, Drop and the rest act on the one shown.
        if matches!(
            a,
            Action::Intercept(
                InterceptCmd::ForwardItem(_)
                    | InterceptCmd::DropItem(_)
                    | InterceptCmd::ForwardAllUpto(_)
                    | InterceptCmd::ForwardKindUpto { .. }
                    | InterceptCmd::DropKindUpto { .. }
                    | InterceptCmd::LetPassOf { .. }
                    | InterceptCmd::StopResponseOf { .. }
                    | InterceptCmd::DiscardItem(_)
            )
        ) {
            continue;
        }
        if matches!(a, Action::PluginMenuItem { .. }) {
            continue;
        }
        // The view rows of a message viewer's menu: its own tabs, a runtime
        // payload (the pane's side); any click on a loaded message has them.
        if matches!(a, Action::MessageView { .. }) {
            continue;
        }
        // A plugin view's action (TV4): a runtime payload (the tab and the
        // plugin's own id); the palette lists it as runtime rows while its
        // tab is shown, and its key comes from the view's keymap table.
        if matches!(a, Action::PluginView { .. }) {
            continue;
        }
        // A plugin row's action (ST6.4): the tab, pane, row key and the
        // plugin's action id; runtime rows of the selected row, no key.
        if matches!(a, Action::PluginRow { .. }) {
            continue;
        }
        // Entity-graph pivot rows (M9b): a runtime `PivotAction` payload the
        // pivot popup builds for the node under the cursor; reached from the
        // popup (`graph.pivot_open`, a palette action), never bound itself.
        if matches!(a, Action::Pivot(_)) {
            continue;
        }
        // Quick Cast rows (QC1): one per loaded cast, carrying its id; the
        // palette reaches them through "Quick Cast…" (`scan.quick_cast`).
        if matches!(a, Action::QuickCastRun { .. }) {
            continue;
        }
        // A point's encoding choices (playtest K2): one row per choice of
        // the selected point, carrying its index; the palette reaches the
        // whole-attack pair (`ritual.encode_default` / `ritual.encode_none`).
        if matches!(
            a,
            Action::Ritual(crate::tools::ritual::actions::RitualCmd::SetEncoding(..))
        ) {
            continue;
        }
        // The method picker's rows (playtest K1): one per method, carrying
        // it; the palette reaches the picker (`recast.method_menu`).
        if matches!(a, Action::RecastSetMethod(_)) {
            continue;
        }
        // A point's own "Remove this point" row (playtest K2): the mouse form
        // carrying the point's index, like the other `mouse.*` affordances;
        // the outline removes the selected point with Delete/Backspace
        // (`tools::ritual::page`) and the palette clears them all
        // (`ritual.clear_points`).
        if matches!(
            a,
            Action::Ritual(crate::tools::ritual::actions::RitualCmd::RemovePoint(_))
        ) {
            continue;
        }
        // A message pane's view rows name their own pane; each is still the
        // palette's view action, as the trees say it (`view_tabs`).
        let a = match a {
            Action::MessageView { view, .. } => Action::View(view),
            other => other,
        };
        assert!(all.contains(&a), "{a:?} is not a palette action");
        assert!(a.is_bindable(), "{a:?}");
    }
    assert_each_action_once(menu);
}

/// Playtest #7 (QA-2321): within one menu no two enabled rows run the same
/// command (a pivot counts as its [`pivot_equivalent`]), and a pivot row
/// with an equivalent is named by that action's title (`→ Send to Recast`,
/// never `→ Cast in Recast`). Runs on every menu a test opens through the
/// app.
pub(crate) fn assert_each_action_once(menu: &Menu) {
    fn walk(entries: &[Entry], out: &mut Vec<(Action, String)>) {
        for e in entries {
            match e {
                Entry::Item(i) if i.disabled.is_none() => {
                    let a = match &i.action {
                        Action::Pivot(p) => match pivot_equivalent(p) {
                            Some(eq) => {
                                let want = Item::new(eq.clone()).label;
                                assert_eq!(
                                    i.label.trim_start_matches("→ "),
                                    want,
                                    "a pivot row is named by its action's title"
                                );
                                eq
                            }
                            None => continue,
                        },
                        other => other.clone(),
                    };
                    out.push((a, i.label.clone()));
                }
                Entry::Submenu(s) => walk(&s.entries, out),
                _ => {}
            }
        }
    }
    let mut rows = Vec::new();
    walk(menu.entries(), &mut rows);
    for (n, (a, label)) in rows.iter().enumerate() {
        if let Some((_, other)) = rows[n + 1..].iter().find(|(b, _)| b == a) {
            panic!("{a:?} is listed twice in one menu: {label:?} and {other:?}");
        }
    }
}

/// UX-01-08 regression: the pivot section is the same height while it
/// loads, when it lands with one pivot, with many, and with none, so the
/// tool rows below never move under the pointer.
#[test]
fn reserved_pivot_rows_never_move_the_rows_below() {
    use hexe_core::graph::{Pivot, PivotAction, PivotGroup};
    use hexe_core::history::HistoryId;
    let tool = || send_entries(None);
    let first_tool_row = |pivots: Option<&[Pivot]>| {
        let mut m = Menu::new(tool());
        let alone = m.is_empty();
        m.prepend(reserve_pivots(pivot_entries_for(pivots, &[]), alone));
        let rows = &m.levels()[0].entries;
        let at = rows
            .iter()
            .position(|e| matches!(e, Entry::Item(i) if i.action == Action::SendToRecast))
            .unwrap_or_else(|| panic!("{rows:?}"));
        (at, m)
    };
    let one = [Pivot::new(
        PivotGroup::Related,
        "→ the parent",
        PivotAction::OpenRequest(HistoryId(3)),
    )];
    let many: Vec<Pivot> = (0..20)
        .map(|n| {
            Pivot::new(
                PivotGroup::Related,
                format!("→ request {n}"),
                PivotAction::OpenRequest(HistoryId(n)),
            )
        })
        .collect();
    let (loading, _) = first_tool_row(None);
    assert_eq!(loading, PIVOT_ROWS + 1, "loading reserves the section");
    for (what, set) in [("one", &one[..]), ("many", &many[..]), ("none", &[][..])] {
        let (at, m) = first_tool_row(Some(set));
        if what == "none" {
            // UX-02-07: an empty section is one row, not a reserved block.
            assert!(at <= 2, "none: one `No pivots here` row and its rule: {at}");
            continue;
        }
        assert_eq!(at, loading, "{what}: the tool rows moved");
        if what == "many" {
            let more = m.levels()[0]
                .entries
                .iter()
                .any(|e| matches!(e, Entry::Submenu(s) if s.label == "More pivots"));
            assert!(more, "the rest is under More pivots");
        }
    }
    // A menu of pivots alone reserves nothing.
    assert!(reserve_pivots(Vec::new(), true).is_empty());
}

/// Playtest #7 (QA-2321): the Traffic row menu's pivot section drops the
/// Send pivots the menu already has, keeps the rest, and a pivot-only menu
/// (the Graph view) keeps one row per command under the action's title.
#[test]
fn pivots_never_repeat_a_row_the_menu_already_has() {
    use hexe_core::graph::{Pivot, PivotAction, PivotGroup};
    use hexe_core::history::HistoryId;
    let id = HistoryId(12);
    let pivots = vec![
        Pivot::new(
            PivotGroup::Send,
            "→ Send to Recast",
            PivotAction::SendToRecast(id),
        ),
        Pivot::new(
            PivotGroup::Send,
            "→ Send to Ritual",
            PivotAction::SendToRitual(id),
        ),
        Pivot::new(
            PivotGroup::Send,
            "→ Send to Scry",
            PivotAction::SendToScry(id),
        ),
        Pivot::new(
            PivotGroup::Scan,
            "→ Open in Recast (for insertion points)",
            PivotAction::RevealInsertion(id),
        ),
        Pivot::new(
            PivotGroup::Related,
            "→ the parent",
            PivotAction::OpenRequest(HistoryId(3)),
        ),
    ];
    let offered = [
        Action::SendToRecast,
        Action::SendToRitual,
        Action::SendToScry,
    ];
    let rows = pivot_entries_for(Some(&pivots), &offered);
    let labels: Vec<&str> = rows
        .iter()
        .map(Entry::label)
        .filter(|l| !l.is_empty())
        .collect();
    assert!(labels.contains(&"→ the parent"), "{labels:?}");
    for gone in [
        "Send to Recast",
        "Send to Ritual",
        "Send to Scry",
        "insertion",
    ] {
        assert!(
            !labels.iter().any(|l| l.contains(gone)),
            "{gone}: {labels:?}"
        );
    }
    // Whole Traffic-like menu: each command once.
    let mut menu = Menu::new([send_entries(None), scry_row_entries(None, None)].concat());
    menu.prepend(rows);
    assert_each_action_once(&menu);
    // Pivot-only (Graph view): one Recast row, not two.
    let alone = Menu::new(pivot_entries_for(Some(&pivots), &[]));
    assert_each_action_once(&alone);
    let recast = alone
        .actions()
        .iter()
        .filter(
            |a| matches!(a, Action::Pivot(p) if pivot_equivalent(p) == Some(Action::SendToRecast)),
        )
        .count();
    assert_eq!(recast, 1);
}

/// UA2 (MENU-03): a `→ … in Traffic` pivot is listed unless the tool's
/// menu already has its own Show in Traffic row (Findings, Canary).
#[test]
fn a_traffic_pivot_gives_way_to_the_tools_show_in_traffic() {
    use hexe_core::graph::{Pivot, PivotAction, PivotGroup};
    use hexe_core::history::HistoryId;
    let pivots = vec![Pivot::new(
        PivotGroup::Evidence,
        "→ its request in Traffic",
        PivotAction::ShowInTraffic(HistoryId(7)),
    )];
    let has = |rows: &[Entry]| rows.iter().any(|e| e.label() == "→ its request in Traffic");
    assert!(has(&pivot_entries_for(Some(&pivots), &[])));
    for own in [
        Action::Findings(crate::tools::findings::actions::FindingsCmd::ShowInTraffic),
        Action::Canary(crate::tools::canary::actions::CanaryCmd::HitShowInTraffic),
    ] {
        assert!(!has(&pivot_entries_for(Some(&pivots), &[own])));
    }
}

fn key(c: char) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, Key::Char(c)))
}

fn named(k: Key) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, k))
}

/// Copy, (sep), Cut (disabled), Paste, Highlight ▸ [Red, Blue], Select all.
fn sample() -> Menu {
    Menu::new(vec![
        Entry::Separator,
        Item::new(Action::Copy).label("Copy").into(),
        Entry::Separator,
        Entry::Separator,
        Item::new(Action::Cut)
            .label("Cut")
            .enabled_if(false, NO_SELECTION)
            .into(),
        Item::new(Action::PasteClipboard).label("Paste").into(),
        Submenu::new(
            "Highlight",
            vec![
                Item::new(Action::History(crate::action::HistoryAction::SetHighlight(
                    None,
                )))
                .label("Red")
                .into(),
                Item::new(Action::SelectAll).label("Blue").into(),
            ],
        )
        .into(),
        Item::new(Action::SelectAll).into(),
        Entry::Separator,
    ])
}

fn selected(m: &Menu) -> Option<String> {
    let l = m.levels().last()?;
    l.selected
        .and_then(|i| l.entries.get(i))
        .map(|e| e.label().to_owned())
}

#[test]
fn stray_separators_are_dropped() {
    let m = sample();
    let shape: Vec<&str> = m
        .entries()
        .iter()
        .map(|e| match e {
            Entry::Separator => "--",
            other => other.label(),
        })
        .collect();
    assert_eq!(
        shape,
        ["Copy", "--", "Cut", "Paste", "Highlight", "Select all"]
    );
    assert!(Menu::new(vec![Entry::Separator]).is_empty());
}

#[test]
fn arrows_skip_disabled_rows_and_wrap() {
    let mut m = sample();
    assert_eq!(selected(&m), None, "a pointer-opened menu selects nothing");
    m.handle(&Action::ScrollDown);
    assert_eq!(selected(&m).as_deref(), Some("Copy"));
    m.handle(&Action::ScrollDown);
    assert_eq!(selected(&m).as_deref(), Some("Paste"), "Cut is disabled");
    m.handle(&Action::FocusNext);
    m.handle(&Action::ScrollDown);
    assert_eq!(selected(&m).as_deref(), Some("Select all"));
    m.handle(&Action::ScrollDown);
    assert_eq!(selected(&m).as_deref(), Some("Copy"), "wraps");
    m.handle(&Action::ScrollUp);
    assert_eq!(selected(&m).as_deref(), Some("Select all"), "wraps back");
    m.handle(&Action::ScrollTop);
    assert_eq!(selected(&m).as_deref(), Some("Copy"));
    m.handle(&named(Key::End));
    assert_eq!(selected(&m).as_deref(), Some("Select all"));
    m.handle(&named(Key::Home));
    assert_eq!(selected(&m).as_deref(), Some("Copy"));
    assert_eq!(m.handle(&Action::Confirm), Outcome::Run(Action::Copy));
}

#[test]
fn mnemonics_cycle_or_run_the_only_match() {
    let mut m = sample();
    // `s`: only "Select all" (enabled) starts with it: runs at once.
    assert_eq!(m.handle(&key('s')), Outcome::Run(Action::SelectAll));
    // `c`: "Copy" and the disabled "Cut": only Copy counts.
    assert_eq!(m.handle(&key('C')), Outcome::Run(Action::Copy));
    // Two enabled matches cycle without running.
    let mut m = Menu::new(vec![
        Item::new(Action::Copy).label("Copy").into(),
        Item::new(Action::CopyUrl).into(),
        Item::new(Action::Cut).label("Cut").into(),
    ]);
    assert_eq!(m.handle(&key('c')), Outcome::Open);
    assert_eq!(selected(&m).as_deref(), Some("Copy"));
    m.handle(&key('c'));
    assert_eq!(selected(&m).as_deref(), Some("Copy URL"));
    m.handle(&key('c'));
    m.handle(&key('c'));
    assert_eq!(selected(&m).as_deref(), Some("Copy"), "cycles");
    assert_eq!(m.handle(&key('z')), Outcome::Open, "no match: nothing");
}

/// QA-90: an open menu takes a rebuild's rows (a disabled row becomes
/// enabled) and keeps the anchor, the highlighted row and an open submenu.
#[test]
fn refresh_takes_new_rows_and_keeps_the_place() {
    let enabled = || {
        let mut m = sample();
        if let Some(Entry::Item(i)) = m.levels[0].entries.get_mut(2) {
            assert_eq!(i.label, "Cut");
            i.disabled = None;
        }
        m
    };
    let mut m = sample().at(Position::new(4, 5));
    m.handle(&key('h'));
    assert_eq!(m.levels().len(), 2);
    m.handle(&Action::ScrollDown);
    assert_eq!(selected(&m).as_deref(), Some("Blue"));
    assert!(!m.refresh(sample()), "same rows: nothing to do");
    assert!(m.refresh(enabled()));
    assert!(m.item(&Action::Cut).is_some_and(|i| i.disabled.is_none()));
    assert_eq!(m.levels().len(), 2, "the submenu stays open");
    assert_eq!(selected(&m).as_deref(), Some("Blue"));
    assert_eq!(m.levels()[0].selected, Some(4), "Highlight");
    assert_eq!(m.anchor, Some(Position::new(4, 5)));
    // The row now runs instead of saying why not.
    let mut m = sample();
    assert!(matches!(
        m.handle(&Action::ActivateMenuRow { level: 0, row: 2 }),
        Outcome::Toast(_)
    ));
    m.refresh(enabled());
    assert_eq!(
        m.handle(&Action::ActivateMenuRow { level: 0, row: 2 }),
        Outcome::Run(Action::Cut)
    );
    // A submenu whose row is gone closes.
    let mut m = sample();
    m.handle(&key('h'));
    m.refresh(Menu::new(vec![Item::new(Action::Copy).into()]));
    assert_eq!(m.levels().len(), 1);
}

#[test]
fn submenus_open_with_right_or_enter_and_close_with_left_or_esc() {
    let mut m = sample();
    m.handle(&key('h'));
    assert_eq!(m.levels().len(), 2, "the only `h` opens the submenu");
    assert_eq!(selected(&m).as_deref(), Some("Red"));
    m.handle(&named(Key::Left));
    assert_eq!(m.levels().len(), 1);
    assert_eq!(selected(&m).as_deref(), Some("Highlight"));
    m.handle(&named(Key::Right));
    assert_eq!(m.levels().len(), 2);
    assert_eq!(
        m.handle(&Action::Cancel),
        Outcome::Open,
        "Esc closes the submenu"
    );
    assert_eq!(m.levels().len(), 1);
    assert_eq!(m.handle(&Action::Confirm), Outcome::Open, "Enter opens it");
    m.handle(&Action::ScrollDown);
    assert_eq!(m.handle(&Action::Confirm), Outcome::Run(Action::SelectAll));
    assert_eq!(m.handle(&Action::Cancel), Outcome::Open);
    assert_eq!(m.handle(&Action::Cancel), Outcome::Close);
    // The menu key closes from anywhere; Quit and the palette escape.
    assert_eq!(sample().handle(&Action::ContextMenu), Outcome::Close);
    assert_eq!(sample().handle(&Action::Quit), Outcome::Run(Action::Quit));
}

#[test]
fn disabled_rows_never_run_and_say_why() {
    let mut m = sample();
    assert_eq!(
        m.handle(&Action::ActivateMenuRow { level: 0, row: 2 }),
        Outcome::Toast("Cut: nothing selected".into())
    );
    // A disabled submenu does not open.
    let mut m = Menu::new(vec![Submenu::new(
        "Convert selection",
        vec![Item::new(Action::Copy).into()],
    )
    .enabled_if(false, READ_ONLY)
    .into()]);
    assert_eq!(
        m.handle(&Action::ActivateMenuRow { level: 0, row: 0 }),
        Outcome::Toast("Convert selection: read-only".into())
    );
    assert_eq!(m.levels().len(), 1);
}

fn at(target: Option<HitTarget>) -> MouseAt {
    MouseAt {
        column: 3,
        row: 3,
        target,
        mods: Mods::NONE,
    }
}

#[test]
fn pointer_press_highlights_release_runs_outside_closes() {
    let mut m = sample();
    let row = |row| Some(HitTarget::MenuRow { level: 0, row });
    assert_eq!(m.handle(&Action::Click(at(row(3)))), Outcome::Open);
    assert_eq!(selected(&m).as_deref(), Some("Paste"), "press highlights");
    // A press on a disabled row highlights nothing.
    m.handle(&Action::Click(at(row(2))));
    assert_eq!(selected(&m).as_deref(), Some("Paste"));
    assert_eq!(
        m.handle(&Action::ActivateMenuRow { level: 0, row: 3 }),
        Outcome::Run(Action::PasteClipboard),
        "release runs"
    );
    // Wheel over the menu moves the highlight; elsewhere it does nothing.
    m.handle(&Action::Scroll {
        at: at(row(0)),
        dir: ScrollDir::Down,
    });
    assert_eq!(selected(&m).as_deref(), Some("Highlight"));
    m.handle(&Action::Scroll {
        at: at(Some(HitTarget::Backdrop)),
        dir: ScrollDir::Down,
    });
    assert_eq!(selected(&m).as_deref(), Some("Highlight"));
    // The border swallows a press; the backdrop closes.
    assert_eq!(
        m.handle(&Action::Click(at(Some(HitTarget::Overlay)))),
        Outcome::Open
    );
    // UX-03-05 #2: the second half of a double click (a double, or the
    // triple after a single click) never closes the menu it opened.
    for half in [
        Action::DoubleClick(at(Some(HitTarget::Backdrop))),
        Action::TripleClick(at(Some(HitTarget::Backdrop))),
    ] {
        assert_eq!(m.handle(&half), Outcome::Open);
    }
    assert_eq!(
        m.handle(&Action::Click(at(Some(HitTarget::Backdrop)))),
        Outcome::Close
    );
    // A right press outside moves the menu; inside it does nothing.
    let outside = at(Some(HitTarget::Pane {
        tool: TabId(2),
        pane: 0,
    }));
    assert_eq!(
        m.handle(&Action::ContextMenuAt(outside.clone())),
        Outcome::Reopen(outside)
    );
    assert_eq!(m.handle(&Action::ContextMenuAt(at(row(0)))), Outcome::Open);
    // A press on a submenu row of level 0 closes an open submenu.
    m.handle(&Action::ActivateMenuRow { level: 0, row: 4 });
    assert_eq!(m.levels().len(), 2);
    m.handle(&Action::Click(at(row(0))));
    assert_eq!(m.levels().len(), 1);
}

// ---- conversions -------------------------------------------------------

fn editor(text: &str) -> Editor {
    Editor::new(HttpMessage::request(text.as_bytes().to_vec()))
}

fn select(ed: &mut Editor, needle: &str) -> Span {
    let hay = ed.message().as_bytes().to_vec();
    let start = hay
        .windows(needle.len())
        .position(|w| w == needle.as_bytes())
        .unwrap_or_else(|| panic!("{needle:?}"));
    let span = Span::new(start, start + needle.len());
    ed.set_selection(span);
    span
}

#[test]
fn conversions_are_byte_exact_one_undo_step_and_keep_the_result_selected() {
    let original = "POST /x?q=a%20b%2Fc HTTP/1.1\r\nX-Tok: aGk/8P8A\r\n\r\nbody";
    let mut ed = editor(original);
    select(&mut ed, "a%20b%2Fc");
    assert_eq!(
        ed.handle(&Action::Convert(Conversion::UrlDecode)),
        EditorOutcome::Edited
    );
    assert_eq!(ed.selected_bytes(), b"a b/c", "result selected");
    // Encoding back is exact for key characters.
    ed.handle(&Action::Convert(Conversion::UrlEncode));
    assert_eq!(ed.selected_bytes(), b"a%20b%2Fc");
    ed.handle(&Action::Undo);
    assert_eq!(ed.selected_bytes(), b"a b/c", "undo restores the selection");
    ed.handle(&Action::Undo);
    assert_eq!(ed.message().as_bytes(), original.as_bytes());
    assert_eq!(ed.selected_bytes(), b"a%20b%2Fc");
    // Base64 decode yields raw bytes (non-UTF-8 kept exactly), and back.
    select(&mut ed, "aGk/8P8A");
    ed.handle(&Action::Convert(Conversion::Base64Decode));
    assert_eq!(ed.selected_bytes(), b"hi?\xf0\xff\x00");
    assert!(
        ed.message().as_bytes().ends_with(b"\r\n\r\nbody"),
        "rest untouched"
    );
    ed.handle(&Action::Convert(Conversion::Base64Encode));
    assert_eq!(ed.selected_bytes(), b"aGk/8P8A");
    ed.handle(&Action::Undo);
    ed.handle(&Action::Undo);
    assert_eq!(ed.message().as_bytes(), original.as_bytes());
    ed.handle(&Action::Redo);
    assert_eq!(ed.selected_bytes(), b"hi?\xf0\xff\x00", "redo reselects");
}

#[test]
fn conversions_refuse_without_changing_a_byte() {
    let original = "GET /%zz HTTP/1.1\r\nX: !!!\r\n\r\n";
    let mut ed = editor(original);
    assert_eq!(
        ed.handle(&Action::Convert(Conversion::UrlDecode)),
        EditorOutcome::Rejected(Rejection::NoSelection)
    );
    select(&mut ed, "!!!");
    assert_eq!(
        ed.handle(&Action::Convert(Conversion::Base64Decode)),
        EditorOutcome::Rejected(Rejection::NotDecodable)
    );
    // Lenient URL decoding of a malformed escape changes nothing.
    select(&mut ed, "%zz");
    assert_eq!(
        ed.handle(&Action::Convert(Conversion::UrlDecode)),
        EditorOutcome::Handled
    );
    let mut ro = editor(original).with_options(EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    });
    select(&mut ro, "!!!");
    assert_eq!(
        ro.handle(&Action::Convert(Conversion::Base64Encode)),
        EditorOutcome::Rejected(Rejection::ReadOnly)
    );
    assert_eq!(ed.message().as_bytes(), original.as_bytes());
    assert_eq!(ro.message().as_bytes(), original.as_bytes());
}

/// Convert never touches a body shown as hex (it has no text to convert
/// and the hex view refuses edits); a selection reaching into it is
/// refused whole, the head part included.
#[test]
fn conversions_refuse_a_selection_reaching_into_a_hex_body() {
    let mut raw = b"POST /u HTTP/1.1\r\nContent-Type: image/png\r\nX: aGk=\r\n\r\n".to_vec();
    raw.extend_from_slice(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\xff\xfe");
    let mut ed = Editor::new(HttpMessage::request(raw.clone()));
    let x = raw.windows(4).position(|w| w == b"aGk=").unwrap_or(0);
    ed.set_selection(Span::new(x, raw.len()));
    for c in Conversion::ALL {
        assert_eq!(
            ed.handle(&Action::Convert(c)),
            EditorOutcome::Rejected(Rejection::BinaryBody),
            "{c:?}"
        );
    }
    assert_eq!(ed.message().as_bytes(), raw.as_slice());
    // The head part alone still converts.
    ed.set_selection(Span::new(x, x + 4));
    assert_eq!(
        ed.handle(&Action::Convert(Conversion::Base64Decode)),
        EditorOutcome::Edited
    );
    assert_eq!(ed.selected_bytes(), b"hi");
}

#[test]
fn the_editor_menu_follows_editability_and_selection() {
    let mut ed = editor("GET / HTTP/1.1\r\n\r\n");
    let m = Menu::new(editor_entries(&ed, None));
    assert_in_palette(&m);
    let reason = |m: &Menu, a: &Action| m.item(a).and_then(|i| i.disabled);
    assert_eq!(reason(&m, &Action::Cut), Some(NO_SELECTION));
    assert_eq!(reason(&m, &Action::Copy), Some(NO_SELECTION));
    assert_eq!(reason(&m, &Action::PasteClipboard), None);
    let convert = m
        .entries()
        .iter()
        .find(|e| e.label() == "Convert selection")
        .and_then(Entry::reason);
    assert_eq!(convert, Some(NO_SELECTION));
    select(&mut ed, "GET");
    let m = Menu::new(editor_entries(&ed, None));
    for a in [
        Action::Cut,
        Action::Copy,
        Action::SelectAll,
        Action::ExpandSelection,
    ] {
        assert_eq!(reason(&m, &a), None, "{a:?}");
    }
    assert_eq!(
        m.item(&Action::ToggleLineNumbers).and_then(|i| i.checked),
        Some(true)
    );
    assert_eq!(
        m.item(&Action::ToggleWrap).and_then(|i| i.checked),
        Some(false)
    );
    let ro = editor("GET / HTTP/1.1\r\n\r\n").with_options(EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    });
    let m = Menu::new(editor_entries(&ro, Some("no request")));
    assert_eq!(reason(&m, &Action::Cut), Some(READ_ONLY));
    assert_eq!(reason(&m, &Action::PasteClipboard), Some(READ_ONLY));
    assert_eq!(reason(&m, &Action::SendToRecast), Some("no request"));
    assert_eq!(reason(&m, &Action::CopyAsCurl), Some("no request"));
    assert_eq!(reason(&m, &Action::SelectAll), None);
}

// ---- through the app -------------------------------------------------

const REQUEST: &str = "GET /a?q=1 HTTP/1.1\r\nHost: a.test\r\nCookie: sid=abc\r\n\r\n";

/// Recast with one tab holding [`REQUEST`], request editor focused,
/// hexe's own clipboard.
fn recast(w: u16, h: u16) -> App {
    let keymap = Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
    let mut state = AppState::new(keymap);
    state.clipboard = Clipboard::new(
        ClipboardConfig {
            backend: ClipboardBackend::Internal,
            ..ClipboardConfig::default()
        },
        Env::default(),
    );
    let mut app = App::with_state(state, w, h);
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(REQUEST.as_bytes().to_vec()),
        target: Target::new(Scheme::Https, "a.test", 443),
    });
    app.keys("alt+shift+r");
    app.settle();
    assert_eq!(app.active(), ToolId::Recast);
    app
}

fn menu(app: &App) -> &Menu {
    match &app.state.overlay {
        Some(Overlay::Menu(m)) => m,
        other => panic!("no menu: {other:?}"),
    }
}

fn focused_selection(app: &App) -> Vec<u8> {
    app.state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .map(|f| f.editor.selected_bytes().to_vec())
        .unwrap_or_default()
}

fn caret(app: &App) -> usize {
    app.state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .map_or(0, |f| f.editor.cursor())
}

/// The screen cell of the first `needle` on screen.
fn cell(app: &App, needle: &str) -> (u16, u16) {
    app.find_text(needle)
}

/// Where menu row `label` of level `level` is on screen.
fn row_cell(app: &App, level: usize, label: &str) -> (u16, u16) {
    let m = menu(app);
    let row = m.levels()[level]
        .entries
        .iter()
        .position(|e| e.label() == label)
        .unwrap_or_else(|| panic!("{label:?}"));
    app.find(|t| *t == HitTarget::MenuRow { level, row })
}

#[test]
fn right_click_moves_the_caret_unless_inside_the_selection() {
    let mut app = recast(120, 40);
    // Select the Host value, then right-click inside it: kept.
    let (x, y) = cell(&app, "Host: a.test");
    app.dbl(x + 7, y);
    assert_eq!(focused_selection(&app), b"a.test");
    app.right_click(x + 8, y);
    assert_eq!(focused_selection(&app), b"a.test", "inside: kept");
    assert!(menu(&app).anchor.is_some());
    assert_eq!(
        menu(&app).item(&Action::Copy).and_then(|i| i.disabled),
        None,
        "the menu acts on the selection"
    );
    app.keys("esc");
    // Outside: the caret moves under the pointer and the selection goes.
    let (cx, cy) = cell(&app, "sid=abc");
    app.right_click(cx + 4, cy);
    assert!(focused_selection(&app).is_empty(), "outside: dropped");
    let at = REQUEST.find("sid=abc").unwrap_or(0) + 4;
    assert_eq!(caret(&app), at, "caret under the pointer");
    assert_eq!(
        menu(&app).item(&Action::Copy).and_then(|i| i.disabled),
        Some(NO_SELECTION)
    );
}

#[test]
fn release_runs_the_pressed_row_hover_selects() {
    let mut app = recast(120, 40);
    app.keys("ctrl+a");
    let (x, y) = cell(&app, "Host");
    app.right_click(x, y);
    let copy = row_cell(&app, 0, "Copy");
    let paste = row_cell(&app, 0, "Paste");
    // E5: hovering an enabled row highlights it, as Enter would run it.
    app.hover(paste.0, paste.1);
    assert_eq!(selected(menu(&app)).as_deref(), Some("Paste"));
    app.hover(copy.0, copy.1);
    assert_eq!(selected(menu(&app)).as_deref(), Some("Copy"));
    // The keyboard still moves it; jitter inside the same row does not
    // take it back.
    app.keys("down");
    assert_ne!(selected(menu(&app)).as_deref(), Some("Copy"));
    app.hover(copy.0 + 1, copy.1);
    assert_ne!(selected(menu(&app)).as_deref(), Some("Copy"));
    // Press on Copy, drag off to Paste, release there: nothing runs.
    app.press(copy.0, copy.1);
    assert_eq!(selected(menu(&app)).as_deref(), Some("Copy"));
    app.release(paste.0, paste.1);
    assert!(matches!(app.state.overlay, Some(Overlay::Menu(_))));
    assert_eq!(app.state.clipboard.internal(), None);
    // Press and release on Copy: it runs and the menu closes.
    app.click(copy.0, copy.1);
    assert!(app.state.overlay.is_none());
    assert_eq!(app.state.clipboard.internal(), Some(REQUEST));
    // A click outside closes without running anything.
    app.right_click(x, y);
    app.click(1, 1);
    assert!(app.state.overlay.is_none());
}

#[test]
fn keyboard_menu_opens_at_the_caret_with_the_first_row_selected() {
    let mut app = recast(120, 40);
    app.keys("alt+m");
    let m = menu(&app);
    assert_eq!(selected(m).as_deref(), Some("Cast request"));
    let caret = app
        .state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .and_then(|f| f.editor.caret_cell());
    assert_eq!(m.anchor, caret, "anchored at the caret");
    assert_eq!(app.chain(), [crate::keymap::Context::Menu]);
    // `?` is a mnemonic-less key here: trapped, nothing happens.
    // (K1 put `Change method` under `Cast request`.)
    app.keys("? down down down");
    assert_eq!(selected(menu(&app)).as_deref(), Some("Send to Ritual"));
    // Shift+F10 toggles it closed; Esc closes too.
    app.keys("shift+f10");
    assert!(app.state.overlay.is_none());
    // `s` matches several rows (Cast request, Send to …, Select all): it
    // moves the highlight and runs nothing.
    app.keys("alt+m s");
    assert_eq!(selected(menu(&app)).as_deref(), Some("Send to Recast"));
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    // End reaches the last row, Vim mode; Enter runs the one above it
    // (Line numbers off).
    app.keys("alt+m end up enter");
    assert!(app.state.overlay.is_none());
    let numbers = app
        .state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .map(|f| f.editor.options().line_numbers);
    assert_eq!(numbers, Some(false));
}

#[test]
fn convert_from_the_menu_is_one_undo_step_in_the_app() {
    let mut app = recast(120, 40);
    let (x, y) = cell(&app, "sid=abc");
    app.dbl(x + 5, y);
    assert_eq!(focused_selection(&app), b"abc");
    app.right_click(x + 5, y);
    let convert = row_cell(&app, 0, "Convert selection");
    app.click(convert.0, convert.1);
    assert_eq!(menu(&app).levels().len(), 2, "release opened the submenu");
    let b64 = row_cell(&app, 1, "Base64-encode");
    app.click(b64.0, b64.1);
    assert!(app.state.overlay.is_none());
    assert_eq!(focused_selection(&app), b"YWJj");
    app.keys("ctrl+z");
    assert_eq!(focused_selection(&app), b"abc");
}

#[test]
fn every_recast_menu_item_is_a_palette_action() {
    let mut app = recast(120, 40);
    app.keys("alt+m");
    assert_in_palette(menu(&app));
    app.keys("esc tab alt+m");
    let m = menu(&app);
    assert_in_palette(m);
    assert_eq!(
        m.item(&Action::Cut).and_then(|i| i.disabled),
        Some(READ_ONLY)
    );
    assert!(m.item(&Action::CastRequest).is_none(), "request pane only");
}

// ---- snapshots ----------------------------------------------------------

#[test]
fn snapshot_editor_menu_at_the_pointer() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = recast(w, h);
        let (x, y) = cell(&app, "Host");
        app.right_click(x + 1, y);
        assert_screen!(app, "menu_editor");
    }
}

#[test]
fn snapshot_menu_clamped_at_the_bottom_right_edge() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = recast(w, h);
        // The response pane's last text row, near the right edge.
        let (x, y) = (w - 3, h - 3);
        app.right_click(x, y);
        let m = menu(&app);
        assert_eq!(m.anchor, Some(ratatui::layout::Position::new(x, y)));
        assert_screen!(app, "menu_edge");
    }
}

/// Regression (E3 review): the menu stays open across a resize with the
/// anchor of the old frame. Shrinking the terminal under an open menu (and
/// an open submenu) keeps it in state so it returns when the terminal
/// grows back. Below the minimum size the "terminal too small" notice
/// shows instead of the menu (QA-195), so a trapped-key menu is never
/// drawn over it; above it the menu (and submenu) draw again.
#[test]
fn an_open_menu_survives_shrinking_the_terminal() {
    let mut app = recast(120, 40);
    app.keys("ctrl+a");
    // The request pane's bottom-right cell: past the text, so inside the
    // all-selection, and far outside a 20×8 or 1×1 screen.
    let tool = app.state.active;
    let (mut x, mut y) = (0, 0);
    for row in 0..40 {
        for col in 0..120 {
            let pane = app.hits().hit(col, row).and_then(HitTarget::pane);
            if pane == Some((tool, 0)) && col + row >= x + y {
                (x, y) = (col, row);
            }
        }
    }
    assert!(x > 20 && y > 8, "({x}, {y})");
    app.right_click(x, y);
    let row = menu(&app)
        .entries()
        .iter()
        .position(|e| e.label() == "Convert selection")
        .unwrap_or_else(|| panic!("no Convert row"));
    app.act(Action::ActivateMenuRow { level: 0, row });
    assert_eq!(menu(&app).levels().len(), 2);
    for (w, h) in [(20, 8), (1, 1), (2, 3), (80, 24)] {
        app.resize(w, h);
        // The overlay stays in state at every size (it returns on resize).
        assert!(matches!(app.state.overlay, Some(Overlay::Menu(_))));
        if w >= crate::ui::MIN_WIDTH && h >= crate::ui::MIN_HEIGHT {
            // Big enough: the submenu, on top, shows a row (hit map drawn).
            app.find(|t| matches!(t, HitTarget::MenuRow { level: 1, .. }));
        }
    }
    // QA-195: at a readable-but-too-small size the notice shows and the
    // menu is not drawn over it (no hit regions to trap a click).
    app.resize(20, 8);
    assert!(app.screen().contains("too small"), "{}", app.screen());
    assert!(app.hits().is_empty(), "no hit regions while too small");
    // Still usable afterwards.
    app.keys("esc esc");
    assert!(app.state.overlay.is_none());
}

#[test]
fn snapshot_convert_submenu_from_the_keyboard() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = recast(w, h);
        app.keys("ctrl+a alt+m");
        let row = menu(&app)
            .entries()
            .iter()
            .position(|e| e.label() == "Convert selection")
            .unwrap_or(0);
        app.act(Action::ActivateMenuRow { level: 0, row });
        assert_eq!(menu(&app).levels().len(), 2);
        assert_screen!(app, "menu_convert_submenu");
    }
}

/// UX A6/E3 review request 1 (theme.md §5): the highlighted menu row is
/// reverse video and bold in 16 colours and no-colour mode, where
/// `selection` is no colour at all, so it is more than `▸` and bold.
#[test]
fn snapshot_convert_submenu_in_16_colours_and_no_colour() {
    use crate::theme::{Depth, Theme, Variant};
    let mut app = recast(80, 24);
    app.keys("ctrl+a alt+m");
    let row = menu(&app)
        .entries()
        .iter()
        .position(|e| e.label() == "Convert selection")
        .unwrap_or(0);
    app.act(Action::ActivateMenuRow { level: 0, row });
    assert_eq!(menu(&app).levels().len(), 2);
    let c16 = app.styled_at(Depth::C16);
    let none = app.styled_with(Theme::builtin(Variant::Dark, Depth::None));
    insta::assert_snapshot!("menu_convert_submenu_80x24_c16", c16);
    insta::assert_snapshot!("menu_convert_submenu_80x24_no_color", none);
}

/// The highlighted row's style at each depth: a selection band in colour,
/// reverse video in 16 colours and no-colour mode; bold everywhere.
#[test]
fn the_highlighted_menu_row_is_a_band_at_every_depth() {
    use crate::theme::{Depth, Theme, Variant};
    use ratatui::style::Modifier;
    let mut app = recast(80, 24);
    app.keys("ctrl+a alt+m");
    let row = menu(&app).levels()[0]
        .selected
        .unwrap_or_else(|| panic!("a keyboard-opened menu highlights a row"));
    let (x, y) = app.find(|t| *t == HitTarget::MenuRow { level: 0, row });
    for depth in [Depth::TrueColor, Depth::C256, Depth::C16, Depth::None] {
        let theme = Theme::builtin(Variant::Dark, depth);
        app.state.theme = theme;
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24))
            .unwrap_or_else(|e| panic!("{e}"));
        term.draw(|f| {
            let _ = crate::ui::render(&app.state, f);
        })
        .unwrap_or_else(|e| panic!("{e}"));
        let buf = term.backend().buffer();
        // The marker, then the label cell right after it.
        assert_eq!(buf[(x, y)].symbol(), "▸", "{depth:?}");
        let label = &buf[(x + 2, y)];
        assert!(label.modifier.contains(Modifier::BOLD), "{depth:?}");
        if theme.reverse_states() {
            assert!(label.modifier.contains(Modifier::REVERSED), "{depth:?}");
        } else {
            assert_eq!(label.bg, theme.selection, "{depth:?}");
            assert_eq!(label.fg, theme.selection_fg, "{depth:?}");
        }
    }
}

/// E5: hover selects enabled rows of the innermost level only.
#[test]
fn hover_selects_enabled_rows_of_the_innermost_level() {
    let mut m = sample();
    let row = |m: &Menu, label: &str| {
        m.entries()
            .iter()
            .position(|e| e.label() == label)
            .unwrap_or_else(|| panic!("{label:?}"))
    };
    let (copy, cut, highlight) = (row(&m, "Copy"), row(&m, "Cut"), row(&m, "Highlight"));
    m.hover(0, copy);
    assert_eq!(selected(&m).as_deref(), Some("Copy"));
    // A disabled row and a row past the end change nothing.
    m.hover(0, cut);
    m.hover(0, 99);
    m.hover(7, 0);
    assert_eq!(selected(&m).as_deref(), Some("Copy"));
    // Hovering a submenu row selects it but does not open it.
    m.hover(0, highlight);
    assert_eq!(m.levels().len(), 1);
    assert_eq!(selected(&m).as_deref(), Some("Highlight"));
    // With the submenu open, the root under it stays as it is.
    assert_eq!(m.handle(&named(Key::Right)), Outcome::Open);
    assert_eq!(m.levels().len(), 2);
    m.hover(0, copy);
    assert_eq!(m.levels().len(), 2);
    assert_eq!(m.levels()[0].selected, Some(highlight));
    m.hover(1, 1);
    assert_eq!(selected(&m).as_deref(), Some("Blue"));
}

/// E5 QA: hover only ever selects. Sweeping over a destructive row,
/// a stray release there (no press) or bare motion reported mid-press
/// (terminals that send it with a button held) never runs it.
#[test]
fn hover_never_runs_a_destructive_row() {
    let mut app = recast(120, 40);
    app.act(Action::RecastNewTab);
    app.settle();
    let (x, y) = app.find(
        |t| matches!(t, HitTarget::Label { press, .. } if **press == Action::RecastSelectTab(0)),
    );
    app.right_click(x, y);
    let close = row_cell(&app, 0, "Close other tabs");
    let rename = row_cell(&app, 0, "Rename tab");
    let still_open = |app: &App| {
        assert!(matches!(app.state.overlay, Some(Overlay::Menu(_))));
        assert!(!app.toast().starts_with("Closed"), "{}", app.toast());
    };
    // Sweep every row and dwell on the destructive one.
    for dy in 0..8 {
        app.hover(close.0, rename.1 + dy);
    }
    app.hover(close.0, close.1);
    app.hover(close.0 + 1, close.1);
    assert_eq!(selected(menu(&app)).as_deref(), Some("Close other tabs"));
    still_open(&app);
    // A release with no press before it runs nothing.
    app.release(close.0, close.1);
    still_open(&app);
    // Press on Close, bare motion to Rename (selects it), release there:
    // press and release differ, nothing runs.
    app.press(close.0, close.1);
    app.hover(rename.0, rename.1);
    assert_eq!(selected(menu(&app)).as_deref(), Some("Rename tab"));
    app.release(rename.0, rename.1);
    still_open(&app);
    // Hovering a disabled row leaves the selection where it was.
    let reopen = row_cell(&app, 0, "Reopen closed tab");
    app.hover(reopen.0, reopen.1);
    assert_eq!(selected(menu(&app)).as_deref(), Some("Rename tab"));
}

/// findings.md section 14 fold 14: disabled rows after the last enabled
/// one are reachable. A click on `▾ n more` scrolls whatever is
/// highlighted (the highlight cannot go there), clamped to the content;
/// a page with no enabled row drops the highlight so Enter runs nothing
/// unseen, and `↑` comes back to the last enabled row.
#[test]
fn the_more_cue_scrolls_onto_trailing_disabled_rows() {
    let mut entries: Vec<Entry> = (0..4)
        .map(|i| Item::new(Action::Copy).label(format!("Row {i}")).into())
        .collect();
    entries.extend((0..30).map(|i| {
        Item::new(Action::Cut)
            .label(format!("Tail {i:02}"))
            .enabled_if(false, NO_SELECTION)
            .into()
    }));
    let mut m = Menu::new(entries);
    m.select_first();
    let mut app = App::sized(80, 24);
    app.request(AppRequest::OpenOverlay(Box::new(Overlay::Menu(m))));
    app.state.dirty = true;
    app.settle();
    // The menu's cue, below the lens context line (whose lens chip has a
    // `▾` of its own).
    let cue = |app: &App| -> Option<(u16, u16)> {
        app.screen().lines().enumerate().skip(2).find_map(|(y, l)| {
            let b = l.find("▾ ")?;
            let x = unicode_width::UnicodeWidthStr::width(l.get(..b).unwrap_or(""));
            Some((u16::try_from(x).ok()?, u16::try_from(y).ok()?))
        })
    };
    assert!(cue(&app).is_some(), "{}", app.screen());
    assert!(!app.screen().contains("Tail 29"));
    // The keyboard alone stops at the last enabled row.
    app.keys("end");
    assert_eq!(selected(menu(&app)).as_deref(), Some("Row 3"));
    assert!(!app.screen().contains("Tail 29"));
    let mut clicks = 0;
    while let Some((x, y)) = cue(&app) {
        clicks += 1;
        assert!(clicks < 10, "the cue never ends:\n{}", app.screen());
        app.click(x, y);
    }
    let screen = app.screen();
    assert!(screen.contains("Tail 29"), "{screen}");
    assert!(screen.contains("▴ "), "{screen}");
    // Clamped: the last row sits on the last line, no blank rows.
    let (x, y) = app.find_text("Tail 29");
    assert_eq!(app.buffer()[(x, y + 1)].symbol(), "━", "{screen}");
    assert_eq!(selected(menu(&app)), None, "no enabled row shown");
    app.keys("enter");
    assert!(matches!(app.state.overlay, Some(Overlay::Menu(_))));
    app.keys("up");
    assert_eq!(selected(menu(&app)).as_deref(), Some("Row 3"));
    assert!(app.screen().contains("Row 3"), "{}", app.screen());
}

/// QA-2262 (model): a refresh that adds rows above the row under the
/// pointer follows that row; a row drawn where another was is unseen once
/// (a click runs nothing, a hover clears it); a scroll marks nothing.
#[test]
fn a_refresh_keeps_the_pointer_row_and_new_rows_need_a_second_look() {
    let rows = |extra: bool| {
        let mut v: Vec<Entry> = Vec::new();
        if extra {
            v.push(Item::new(Action::Cut).label("New A").into());
            v.push(Item::new(Action::Undo).label("New B").into());
        }
        v.push(Item::new(Action::Copy).label("Copy").into());
        v.push(Item::new(Action::PasteClipboard).label("Paste").into());
        Menu::new(v)
    };
    let mut m = rows(false);
    m.at_pointer(ratatui::layout::Position::new(10, 10));
    assert_eq!(m.under_pointer, Some(0));
    m.note_drawn(&[(0, 10, 0), (0, 11, 1)]);
    // A scroll-like redraw without a refresh marks nothing.
    m.note_drawn(&[(0, 10, 1)]);
    m.note_drawn(&[(0, 10, 0), (0, 11, 1)]);
    let release = |m: &mut Menu, row: usize| m.handle(&Action::ActivateMenuRow { level: 0, row });
    assert!(m.refresh(rows(true)));
    assert_eq!(m.under_pointer, Some(2), "follows Copy");
    m.note_drawn(&[(0, 8, 0), (0, 9, 1), (0, 10, 2), (0, 11, 3)]);
    // Copy and Paste stayed where they were: they run.
    assert_eq!(release(&mut m, 2), Outcome::Run(Action::Copy));
    let mut m2 = m.clone();
    // New A appeared: one click runs nothing, the next runs it.
    assert_eq!(
        release(&mut m, 0),
        Outcome::Toast(MENU_CHANGED_TOAST.to_owned())
    );
    assert_eq!(release(&mut m, 0), Outcome::Run(Action::Cut));
    // A hover counts as seeing it.
    let mut m3 = m2.clone();
    m2.hover(0, 1);
    assert_eq!(release(&mut m2, 1), Outcome::Run(Action::Undo));
    // UA2 (GLOBAL-07): once it has been on screen a moment, the first
    // click runs it (with hover off no motion ever arrives).
    m3.expire_unseen();
    assert_eq!(release(&mut m3, 0), Outcome::Run(Action::Cut));
}

/// QA-MENU-3: the same in an open submenu (a service's `Run` list, whose
/// rows start tools): a tool found while it is open takes the row the user
/// aimed at. The frame that first shows a submenu marks nothing.
#[test]
fn a_new_row_in_an_open_submenu_needs_a_second_look() {
    let menu = |tools: &[(&str, Action)]| {
        let rows = tools
            .iter()
            .map(|(label, run)| Item::new(run.clone()).label(*label).into())
            .collect();
        Menu::new(vec![Submenu::new("Run", rows).into()])
    };
    let ffuf = ("ffuf", Action::Copy);
    let nmap = ("nmap", Action::Cut);
    let release = |m: &mut Menu, row: usize| m.handle(&Action::ActivateMenuRow { level: 1, row });
    let mut m = menu(std::slice::from_ref(&ffuf));
    m.note_drawn(&[(0, 5, 0)]);
    assert!(m.open_submenu("Run"));
    m.note_drawn(&[(0, 5, 0), (1, 5, 0)]);
    assert!(m.refresh(menu(&[nmap, ffuf.clone()])));
    m.note_drawn(&[(0, 5, 0), (1, 5, 0), (1, 6, 1)]);
    let toast = Outcome::Toast(MENU_CHANGED_TOAST.to_owned());
    let mut hovered = m.clone();
    assert_eq!(release(&mut m, 0), toast, "nmap took ffuf's cell");
    assert_eq!(release(&mut m, 0), Outcome::Run(Action::Cut));
    hovered.hover(1, 0);
    assert_eq!(release(&mut hovered, 0), Outcome::Run(Action::Cut));
    // A list that opens in the very frame of a refresh was not there to aim
    // at: its rows run at once.
    let mut m = menu(std::slice::from_ref(&ffuf));
    m.note_drawn(&[(0, 5, 0)]);
    assert!(m.refresh(menu(&[ffuf, ("nuclei", Action::Undo)])));
    assert!(m.open_submenu("Run"));
    m.note_drawn(&[(0, 5, 0), (1, 5, 0), (1, 6, 1)]);
    assert_eq!(release(&mut m, 1), Outcome::Run(Action::Undo));
}

/// UA2 (MAP-02): `open_submenu` opens a root submenu by its label; a
/// disabled one opens once a refresh enables it, and an open one stays
/// open where its row moved when rows land above it.
#[test]
fn a_submenu_opened_by_label_survives_refreshes() {
    let run = |enabled: bool| -> Entry {
        let s = Submenu::new("Run", vec![Item::new(Action::Copy).label("ffuf").into()]);
        if enabled {
            s.into()
        } else {
            s.enabled_if(false, "checking…").into()
        }
    };
    let mut m = Menu::new(vec![
        Item::new(Action::Cut).label("Include").into(),
        run(false),
    ]);
    assert!(!m.open_submenu("Run"), "disabled: not now");
    assert!(m.refresh(Menu::new(vec![
        Item::new(Action::Cut).label("Include").into(),
        run(true),
    ])));
    assert_eq!(m.levels().len(), 2, "opened once enabled");
    // Rows land above it: it stays open on its row.
    assert!(m.refresh(Menu::new(vec![
        Item::new(Action::Undo).label("Pivot").into(),
        Entry::Separator,
        Item::new(Action::Cut).label("Include").into(),
        run(true),
    ])));
    assert_eq!(m.levels().len(), 2);
    assert_eq!(m.levels()[1].parent_row, 3);
    assert!(!m.open_submenu("Nope"));
}

/// UA2 review (GLOBAL-07): the unseen window is measured on the app's
/// input clock, so a slow machine never turns the guard off in a test and
/// the click right after a refresh is caught, the one 600 ms later runs.
#[test]
fn the_unseen_window_runs_on_the_input_clock() {
    let rows = |extra: bool| {
        let mut v: Vec<Entry> = Vec::new();
        if extra {
            v.push(Item::new(Action::Cut).label("New A").into());
        }
        v.push(Item::new(Action::Copy).label("Copy").into());
        Menu::new(v)
    };
    let t0 = std::time::Instant::now();
    let mut m = rows(false);
    m.at_pointer(ratatui::layout::Position::new(10, 10));
    m.note_drawn(&[(0, 10, 0)]);
    m.clock = Some(t0);
    assert!(m.refresh(rows(true)));
    m.note_drawn(&[(0, 9, 0), (0, 10, 1)]);
    let release = |m: &mut Menu, row: usize| m.handle(&Action::ActivateMenuRow { level: 0, row });
    let mut late = m.clone();
    // Real time may pass; the input clock has not moved.
    m.clock = Some(t0 + UNSEEN_FOR - std::time::Duration::from_millis(1));
    assert_eq!(
        release(&mut m, 0),
        Outcome::Toast(MENU_CHANGED_TOAST.to_owned())
    );
    late.clock = Some(t0 + UNSEEN_FOR);
    assert_eq!(release(&mut late, 0), Outcome::Run(Action::Cut));
}

/// UA2 review: a submenu asked for while disabled does not pop open
/// later once the user has acted in the menu, and a submenu that was open
/// and turned disabled is not armed to reopen by itself.
#[test]
fn a_wanted_submenu_never_opens_under_the_users_hands() {
    let run = |enabled: bool| -> Entry {
        let s = Submenu::new("Run", vec![Item::new(Action::Copy).label("ffuf").into()]);
        if enabled {
            s.into()
        } else {
            s.enabled_if(false, "checking…").into()
        }
    };
    let menu = |enabled: bool| {
        Menu::new(vec![
            Item::new(Action::Cut).label("Include").into(),
            run(enabled),
        ])
    };
    let mut m = menu(false);
    assert!(!m.open_submenu("Run"));
    let _ = m.handle(&Action::ScrollDown);
    assert!(m.refresh(menu(true)));
    assert_eq!(m.levels().len(), 1, "the user moved: no surprise open");

    // Open, then disabled by a refresh, then enabled again: stays shut.
    let mut m = menu(true);
    assert!(m.open_submenu("Run"));
    assert!(m.refresh(Menu::new(vec![
        Item::new(Action::Undo).label("Pivot").into(),
        Item::new(Action::Cut).label("Include").into(),
        run(false),
    ])));
    assert_eq!(m.levels().len(), 1);
    assert!(m.refresh(Menu::new(vec![
        Item::new(Action::Undo).label("Pivot").into(),
        Item::new(Action::Cut).label("Include").into(),
        run(true),
    ])));
    assert_eq!(m.levels().len(), 1, "not re-armed while it was disabled");
}
