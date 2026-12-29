//! ux-loop iteration 3 (UX-03-01): a status-row click runs the action that
//! was drawn when the user aimed. The anchors keep their cells under any
//! toast or start-up note, and a button that just appeared under the
//! pointer does nothing for [`crate::app::STATUS_SETTLE`].

use crate::action::Action;
use crate::hit::HitTarget;
use crate::shell::quick_menu::ShellCmd;
use crate::testkit::App;
use crate::toast::ToastLevel;
use crate::tools::AppRequest;

/// The x of each anchor's button on the status row (`None`: not drawn).
fn anchor_xs(app: &App) -> Vec<Option<u16>> {
    let (w, h) = app.size();
    let y = h.saturating_sub(1);
    [
        Action::Shell(ShellCmd::GoMenu),
        Action::CommandPalette,
        Action::Shell(ShellCmd::SpaceMenu),
    ]
    .iter()
    .map(|want| {
        (0..w).find(|x| matches!(app.hits().hit(*x, y), Some(HitTarget::Button(a)) if **a == *want))
    })
    .collect()
}

/// (a) The three anchors sit at the same x with no toast, a short toast,
/// a long toast, a link toast and the start-up note, at every width. QA-2737
/// (ST0.b1): except where a toast of at most 48 cells would be cut: it then
/// shows whole and the cluster gives way (`Space menu` first).
#[test]
fn a_toast_never_moves_an_anchor() {
    for (w, h) in [(80, 24), (100, 30), (120, 40), (160, 45)] {
        let mut app = App::sized(w, h);
        app.lens();
        let base = anchor_xs(&app);
        assert!(base.iter().all(Option::is_some), "{w}: {base:?}");
        let toasts = [
            "Saved".to_owned(),
            "config.toml loads again · applied".to_owned(),
            "x".repeat(48),
            "Created F-2 · {findings.show} goes there".to_owned(),
        ];
        for text in toasts {
            app.request(AppRequest::ToastWithKeys(text.clone(), ToastLevel::Info));
            app.settle();
            let shown = app.state.toast.as_ref().map(|t| t.text.clone());
            let last = app.screen().lines().last().unwrap_or_default().to_owned();
            if anchor_xs(&app) != base {
                let shown = shown.unwrap_or_default();
                assert!(
                    unicode_width::UnicodeWidthStr::width(shown.as_str()) <= 48
                        && last.contains(&shown),
                    "{w}: {text} moved an anchor and is not whole: {last}"
                );
            }
            app.state.toast = None;
            app.state.dirty = true;
            app.settle();
        }
        app.state.show_start_note(crate::app::TEMPORARY_HINT);
        app.settle();
        assert_eq!(anchor_xs(&app), base, "{w}: start note\n{}", app.screen());
    }
}

/// A cut link toast keeps its link clause and its `↗`.
#[test]
fn a_cut_link_toast_keeps_its_link_clause() {
    let t = super::status_bar::toast_text(
        "✓ ",
        "Created F-2 from request #2041 in the example · Alt+Shift+F goes there",
        true,
        40,
    );
    assert!(t.ends_with(" · Alt+Shift+F goes there ↗"), "{t}");
    assert!(t.contains('…'), "{t}");
    assert!(crate::ui::width(&t) <= 40, "{t}");
    let whole = super::status_bar::toast_text("", "Sent to Recast #1", true, 40);
    assert_eq!(whole, "Sent to Recast #1 ↗");
}

/// (b) A toast link at R is replaced by a hint: a press in R 100 ms later
/// runs nothing; 700 ms later it runs the hint that is there.
#[test]
fn a_press_on_a_button_that_just_changed_runs_nothing() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        app.lens();
        app.tick(1000);
        app.request(AppRequest::ToastWithKeys(
            "Created F-2 · {findings.show} goes there".into(),
            ToastLevel::Success,
        ));
        app.settle();
        let link = Action::from_id("findings.show").unwrap_or_else(|| panic!("no action"));
        let (x, y) = app.find(|t| matches!(t, HitTarget::Button(a) if **a == link));
        // The user reads it and aims at it.
        app.tick(1000);
        // The toast ends: the row is re-laid with the hints.
        app.state.toast = None;
        app.state.dirty = true;
        app.settle();
        let now_there = match app.hits().hit(x, y) {
            Some(HitTarget::Button(a)) => Some((**a).clone()),
            _ => None,
        };
        app.tick(100);
        app.state.applied.clear();
        app.click(x, y);
        // A release over no target is a plain `Click`; nothing else runs.
        app.state.applied.retain(|a| !matches!(a, Action::Click(_)));
        assert!(
            app.state.applied.is_empty(),
            "{w}: ran {:?} 100 ms after the change",
            app.state.applied
        );
        // The click gap above is past the settle time: it runs now.
        if let Some(action) = now_there {
            app.state.applied.clear();
            app.click(x, y);
            assert!(
                app.state.applied.contains(&action),
                "{w}: {:?} did not run: {:?}",
                action,
                app.state.applied
            );
        }
    }
}

/// QA-MENU-3: a double click on what opens a window leaves it open. On
/// `^G go to` and `findings N` the second press closed it again.
#[test]
fn a_double_click_opens_a_window_once() {
    let opens = [
        Action::Shell(ShellCmd::GoMenu),
        Action::CommandPalette,
        Action::Shell(ShellCmd::SpaceMenu),
        Action::Shell(ShellCmd::FindingsMenu),
    ];
    for (w, h) in [(80, 24), (120, 40), (160, 45)] {
        for action in &opens {
            let mut app = App::sized(w, h);
            app.lens();
            app.tick(1000);
            let button = HitTarget::Button(Box::new(action.clone()));
            let (first, y) = app.find(|t| *t == button);
            let on = |x: &u16| app.hits().hit(*x, y) == Some(&button);
            let cells: Vec<u16> = (first..w).filter(on).collect();
            for x in cells {
                let case = format!("{} at {x},{y} of {w}x{h}", action.id());
                app.dbl(x, y).settle();
                assert!(app.state.overlay.is_some(), "{case}:\n{}", app.screen());
                app.keys("esc").tick(1000);
                assert!(app.state.overlay.is_none(), "{case}:\n{}", app.screen());
                app.tick(1000);
            }
        }
    }
}

/// The first frame's buttons are live at once (nothing changed under the
/// pointer), and an anchor that never moves is always live.
#[test]
fn anchors_are_live_through_a_toast() {
    let mut app = App::sized(120, 40);
    app.lens();
    app.tick(1000);
    let go = Action::Shell(ShellCmd::GoMenu);
    let (x, y) = app.find(|t| matches!(t, HitTarget::Button(a) if **a == go));
    app.request(AppRequest::Toast("Saved".into(), ToastLevel::Info));
    app.settle();
    app.state.applied.clear();
    app.click(x, y);
    assert!(app.state.applied.contains(&go), "{:?}", app.state.applied);
}

/// (UX-03-01 #3, UX-03-03 #1) The start-up note is muted text, not a
/// toast; the example project's says it is the example, never `Save
/// project as`.
#[test]
fn the_start_note_is_no_toast_and_the_example_never_offers_save_as() {
    // Where the hints leave it room (it never takes a hint's cells).
    let mut app = App::sized(160, 45);
    app.lens();
    app.state.start_project(
        crate::project::ProjectInfo {
            temporary: true,
            ..Default::default()
        },
        false,
    );
    app.settle();
    assert!(app.state.toast.is_none());
    let last = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(last.contains("Temporary"), "{last}");
    app.state.start_example(None, false);
    app.settle();
    let last = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(last.contains("Example project"), "{last}");
    assert!(!last.contains("Save project as"), "{last}");
    // The note is stamped with the real clock: room for a slow test run.
    app.tick(20_000);
    app.settle();
    let last = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(!last.contains("Example project"), "{last}");
}

// ---- UX-03-04: hit rectangles match what is drawn in them --------------

/// A lens app with twenty Traffic rows, the lens shell, `w`x`h`.
fn rows_app(w: u16, h: u16) -> App {
    let mut s = crate::app::AppState::new(
        crate::keymap::Keymap::defaults().unwrap_or_else(|e| panic!("{e}")),
    );
    s.proxy.history = Some(20);
    s.tools[crate::tools::ToolId::Proxy.index()] =
        Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
    s.theme_inputs.shell = crate::shell::Shell::Lens;
    s.theme = s.theme.with_shell(crate::shell::Shell::Lens);
    let mut app = App::with_state(s, w, h);
    app.settle();
    app
}

/// The text a rect covers on `screen` (one row).
fn text_in(screen: &str, r: ratatui::layout::Rect) -> String {
    let line = screen.lines().nth(usize::from(r.y)).unwrap_or_default();
    line.chars()
        .skip(usize::from(r.x))
        .take(usize::from(r.width))
        .collect()
}

/// What a status-line hint's verb promises, for the verbs the audit
/// knows (the rest are checked for overlap only).
fn verb_actions(verb: &str) -> Option<Vec<Action>> {
    Some(match verb {
        "go to" => vec![Action::Shell(ShellCmd::GoMenu)],
        "palette" => vec![Action::CommandPalette],
        "menu" => vec![Action::Shell(ShellCmd::SpaceMenu)],
        "peek" | "close peek" => vec![
            Action::View(crate::action::ViewCmd::Peek),
            Action::Target(crate::action::TargetCmd::MapPeek),
        ],
        "mode" => vec![Action::Shell(ShellCmd::ModeMenu)],
        "recast" => vec![Action::SendToRecast],
        _ => return None,
    })
}

/// UX-03-04 #1: over Traffic, Held, Map, Findings, Signals, Jobs and
/// Recast at 80x24, 120x40 and 160x45: buttons of different actions never
/// overlap, a status hint runs what its verb says, and nothing on the
/// context line reaches into the rail.
#[test]
fn every_button_rect_is_its_drawn_text_and_runs_what_it_says() {
    use crate::shell::lens::Lens;
    let places: Vec<Action> = vec![
        Action::GoLens(Lens::Traffic),
        Action::GoLens(Lens::Held),
        Action::GoLens(Lens::Map),
        Action::GoLens(Lens::Findings),
        Action::GoLens(Lens::Signals),
        Action::GoLens(Lens::Jobs),
        Action::SwitchToRecast,
    ];
    for (w, h) in [(80, 24), (120, 40), (160, 45)] {
        for place in &places {
            let mut app = rows_app(w, h);
            app.act(place.clone());
            app.settle();
            let screen = app.screen();
            let buttons: Vec<(ratatui::layout::Rect, Action)> = app
                .hits()
                .regions()
                .iter()
                .filter_map(|(r, t)| match t {
                    HitTarget::Button(a) => Some((*r, (**a).clone())),
                    _ => None,
                })
                .collect();
            for (i, (r, a)) in buttons.iter().enumerate() {
                for (r2, a2) in buttons.iter().skip(i + 1) {
                    assert!(
                        a == a2 || !r.intersects(*r2),
                        "{w}x{h} {place:?}: {a:?} {r:?} overlaps {a2:?} {r2:?}\n{screen}"
                    );
                }
            }
            // The status line: a hint runs what its verb says.
            let status_y = h - 1;
            for (r, a) in buttons.iter().filter(|(r, _)| r.y == status_y) {
                let text = text_in(&screen, *r);
                let verb = text.split_once(' ').map_or("", |(_, v)| v.trim());
                if let Some(want) = verb_actions(verb) {
                    assert!(
                        want.contains(a),
                        "{w}x{h} {place:?}: `{text}` runs {a:?}\n{screen}"
                    );
                }
            }
            // The context line's crumbs stay out of the rail.
            let rail = app
                .hits()
                .notes_for(crate::shell::rail::RAIL_NOTE)
                .find_map(|(_, n)| match n {
                    crate::hit::LayoutNote::Area(r) => Some(r),
                    _ => None,
                });
            if let Some(rail) = rail {
                for (r, t) in app.hits().regions() {
                    if matches!(t, HitTarget::Button(a) if matches!(**a, Action::History(_))) {
                        assert!(
                            !r.intersects(rail),
                            "{w}x{h} {place:?}: {t:?} in the rail\n{screen}"
                        );
                    }
                }
            }
        }
    }
}

/// UX-03-04 #2 (F-MA-04): every cell of the Traffic header maps to the
/// column whose label is drawn there (or one cell of padding), never to a
/// neighbour's free cells.
#[test]
fn a_header_cell_sorts_by_the_column_drawn_under_it() {
    use crate::action::HistoryAction;
    for (w, h) in [(80, 24), (120, 40)] {
        let app = rows_app(w, h);
        let screen = app.screen();
        let mut checked = 0;
        // ST5: a heading is its node; its gesture is the sort.
        for (r, t) in app.hits().lowered() {
            let HitTarget::Button(a) = t else { continue };
            let Action::History(HistoryAction::SortBy(c)) = **a else {
                continue;
            };
            let text = text_in(&screen, r);
            let label = crate::tools::proxy::lens_list::header(
                crate::tools::proxy::lens_list::Col::Hist(c),
            );
            // (P-DE-14: the padding cell after it shows the column's edge.)
            let trimmed = text.trim_matches([' ', '│']).trim_end_matches(['▲', '▼']);
            assert!(
                !trimmed.is_empty() && label.starts_with(trimmed),
                "{w}: {c:?}'s target reads `{text}`, not `{label}`\n{screen}"
            );
            assert!(
                text.chars().count() <= label.chars().count() + 3,
                "{w}: {c:?}'s target `{text}` is wider than its label"
            );
            checked += 1;
        }
        assert!(checked >= 3, "{w}: only {checked} header targets\n{screen}");
    }
}

// ---- UX-03-02: the peek has a mouse path at every width -----------------

fn peek_open(app: &App) -> bool {
    // The peek shows the selected row's response under the list.
    app.screen().contains("HTTP/1.1 200 OK")
}

/// At 80x24 the peek opens by three mouse routes and closes in one click:
/// the `peek` hint, the row menu's `Peek`, a second click on the selected
/// row.
#[test]
fn the_peek_opens_by_mouse_at_80_columns() {
    let peek = Action::View(crate::action::ViewCmd::Peek);
    // The hint is on the row from the first selection.
    let mut app = rows_app(80, 24);
    app.tick(1000);
    let (x, y) = app.find(|t| matches!(t, HitTarget::Button(a) if **a == peek));
    assert_eq!(y, 23, "on the status line\n{}", app.screen());
    app.click(x, y);
    assert!(peek_open(&app), "the hint opened it\n{}", app.screen());
    // One click closes it: a click on the selected row.
    let (x, y) = app.find(|t| {
        matches!(
            t,
            HitTarget::Row {
                pane: 0,
                row: 1,
                ..
            }
        )
    });
    app.click(x, y).tick(0);
    assert!(!peek_open(&app), "one click closed it\n{}", app.screen());

    // The row menu's first row after the pivots.
    let mut app = rows_app(80, 24);
    let (x, y) = app.find(|t| {
        matches!(
            t,
            HitTarget::Row {
                pane: 0,
                row: 1,
                ..
            }
        )
    });
    app.right_click(x, y);
    let (mx, my) = app.find_text("Peek");
    app.click(mx, my);
    assert!(peek_open(&app), "the row menu opened it\n{}", app.screen());

    // A second click on the selected row.
    let mut app = rows_app(80, 24);
    let (x, y) = app.find(|t| {
        matches!(
            t,
            HitTarget::Row {
                pane: 0,
                row: 0,
                ..
            }
        )
    });
    app.click(x, y);
    assert!(!peek_open(&app), "a first click only selects");
    app.click(x, y);
    // It waits for a double click first (UX-03-02, PEEK_CLICK_DELAY).
    app.tick(0);
    assert!(peek_open(&app), "the second click peeked\n{}", app.screen());
    assert!(
        app.state.applied.contains(&peek),
        "ran as the action (a tutorial step sees it)"
    );
}

// ---- UX-03-03: hints and toasts say only what is true --------------------

/// `ctrl+t` off names what it forwarded, with a link to Traffic.
#[test]
fn turning_intercept_off_names_what_it_forwarded() {
    use crate::tools::proxy::intercept::off_forwarded_text;
    assert_eq!(
        off_forwarded_text(1, 0),
        "Intercept off · 1 held request forwarded · {lens.traffic} shows it"
    );
    assert_eq!(
        off_forwarded_text(3, 0),
        "Intercept off · 3 held requests forwarded · {lens.traffic} shows it"
    );
    assert_eq!(
        off_forwarded_text(3, 1),
        "Intercept off · 3 held forwarded, 1 edited · {lens.traffic} shows it"
    );
    assert_eq!(
        crate::toast::link_of(&off_forwarded_text(1, 0)),
        Some(Action::GoLens(crate::shell::lens::Lens::Traffic))
    );
}

/// In the example project Save project as… is a disabled palette row with
/// its reason; choosing it says why and runs nothing.
#[test]
fn save_as_is_disabled_with_its_reason_in_the_example() {
    let mut app = rows_app(120, 40);
    app.state.start_example(None, false);
    app.act(Action::CommandPalette);
    app.type_text("save project as");
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains(crate::app::EXAMPLE_NO_SAVE_AS),
        "the row says why\n{screen}"
    );
    app.keys("enter");
    assert!(
        !matches!(app.state.overlay, Some(crate::app::Overlay::Projects(_))),
        "nothing ran"
    );
    assert!(
        app.toast().contains(crate::app::EXAMPLE_NO_SAVE_AS),
        "{}",
        app.toast()
    );
}

/// `F9 points` from the Traffic list with a row selected opens its
/// exchange and enters the mode in one action; with no row it is no hint.
#[test]
fn points_from_the_list_open_the_exchange_and_enter_the_mode() {
    let toggle = Action::Insertion(crate::tools::insertion::InsertionCmd::Toggle);
    let mut app = rows_app(120, 40);
    app.act(toggle);
    app.settle();
    assert!(
        app.state.insertion.is_some() || app.toast().contains("No insertion points"),
        "entered (or said the request has none): {}\n{}",
        app.toast(),
        app.screen()
    );
    assert!(!app.toast().contains("focus one"), "{}", app.toast());
}

// ---- UX-03-06: modes end where the work starts ----------------------------

/// A click on request text that is not a point keeps the mode and says why.
#[test]
fn a_click_beside_the_points_keeps_the_mode() {
    let toggle = Action::Insertion(crate::tools::insertion::InsertionCmd::Toggle);
    let mut app = rows_app(120, 40);
    app.act(toggle);
    app.settle();
    let Some((tool, pane)) = app.state.insertion.as_ref().map(|v| (v.tool(), v.pane())) else {
        return; // the example request had no points: nothing to check
    };
    let (x, y) = app.find(|t| t.pane() == Some((tool, pane)) && t.point_index().is_none());
    app.tick(1000);
    app.click(x, y);
    assert!(app.state.insertion.is_some(), "kept\n{}", app.screen());
    assert!(
        app.toast().contains("Not an insertion point"),
        "{}",
        app.toast()
    );
}

// ---- UX-03-08: existing actions get a route --------------------------------

/// The Recast tab menu opens by its action (key, palette, Space `tab…`).
#[test]
fn the_recast_tab_menu_opens_by_its_action() {
    let mut app = App::sized(120, 40);
    app.lens().act(Action::SwitchToRecast);
    app.act(Action::RecastNewTab);
    app.act(Action::RecastTabMenu);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("Rename tab"), "{screen}");
    assert!(screen.contains("Duplicate tab"), "{screen}");
}

/// Space `projects…`: Open, New, Save as and Recent in one menu.
#[test]
fn the_projects_menu_lists_the_project_actions() {
    let mut app = App::sized(120, 40);
    app.lens();
    app.act(Action::Shell(ShellCmd::Projects));
    app.settle();
    let screen = app.screen();
    for row in [
        "Open project",
        "New project",
        "Save project as",
        "Recent projects",
    ] {
        assert!(screen.contains(row), "{row}\n{screen}");
    }
}

/// UX-03-01 regression (pty `pty_config_broken`): a toast outranks the
/// start-up note, so `config.toml loads again` is whole at 100 columns in
/// the first seconds of a temporary project.
#[test]
fn a_toast_outranks_the_start_note() {
    let mut app = App::sized(100, 30);
    app.lens();
    app.state.show_start_note(crate::app::TEMPORARY_HINT);
    app.request(AppRequest::Toast(
        "config.toml loads again · applied".into(),
        ToastLevel::Success,
    ));
    app.settle();
    let screen = app.screen();
    let last = screen.lines().last().unwrap_or_default();
    assert!(last.contains("config.toml loads again"), "{last}");
    assert!(!last.contains("Temporary"), "{last}");
}

/// Merge-48 regression (pty `pty_config_broken`, half of its runs): with
/// the proxy stopped the left text is long (`0/0 │ Proxy stopped ·
/// Intercept off`), and beside the fixed anchors a toast kept 25 cells at
/// 100 columns: `✓ config.toml loads agai…`, `✗ Proxy not started: por…`.
/// The left goes bare for the toast, the toast is whole, the anchors stay.
#[test]
fn a_toast_is_whole_beside_a_stopped_proxy() {
    use crate::engine::{EngineNotice, ListenerState};
    let mut app = App::sized(100, 30);
    app.lens();
    app.state
        .handle_notice(EngineNotice::Listener(ListenerState::Stopped {
            addr: std::net::SocketAddr::from(([127, 0, 0, 1], 8080)),
            reason: "port in use".to_owned(),
        }));
    app.settle();
    let before = app.screen();
    let last = before.lines().last().unwrap_or_default().to_owned();
    assert!(last.contains("Proxy stopped"), "{last}");
    let anchors = anchor_xs(&app);
    assert!(anchors.iter().all(Option::is_some), "{anchors:?}");
    for text in [
        "config.toml loads again · applied",
        "Proxy not started: port in use",
    ] {
        app.request(AppRequest::Toast(text.into(), ToastLevel::Success));
        app.settle();
        let screen = app.screen();
        let last = screen.lines().last().unwrap_or_default();
        assert!(last.contains(text), "{last}");
        assert_eq!(anchor_xs(&app), anchors, "{last}");
    }
}
