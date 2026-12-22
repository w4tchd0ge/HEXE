//! **The tutorial by mouse alone** (QA-2052; `docs/design/tutorial.md` §4:
//! a step completes on an `Action`, "key and mouse alike").
//!
//! Plays every chapter over the real example project with clicks at the
//! targets the frame recorded (and typed text where a step types), never a
//! key and never `[ Show me ]`: a Look by the callout's `[ Next ]`, a Press
//! or Do by the gestures of its plan below. A step that does not complete by
//! its gestures fails the test: its mouse route is missing.

use std::time::Duration;

use ratatui::layout::Rect;

use super::headless_tests::{fixture_with, settle, wait_drawn, LOADED_WAIT};
use crate::action::Action;
use crate::app::tutorial_app::{ANCHOR_SLOT, TUTORIAL_NOTE};
use crate::app::Overlay;
use crate::hit::{HitTarget, LayoutNote};
use crate::testkit::{App, RealEngine};
use crate::tutorial::model::{self, ActionMatcher, Kind};
use crate::tutorial::TutorialCmd;

/// One mouse gesture (or typed text) of a step's plan.
#[derive(Debug, Clone, Copy)]
enum G {
    /// Click the lit anchor.
    Anchor,
    /// Double-click the lit anchor.
    DblAnchor,
    /// Move the pointer over the lit anchor.
    HoverAnchor,
    /// Click the visible control running this action (a button, a status
    /// line hint, a menu or palette row; `a.*` for a family).
    Act(&'static str),
    /// Click a row of the list other than the selected one.
    OtherRow,
    /// Click the Traffic row of this path.
    Row(&'static str),
    /// Double-click the Traffic row of this path.
    DblRow(&'static str),
    /// Type this text (the only keys a mouse run presses).
    Type(&'static str),
    /// Double-click the cell after the first cell of this text inside the
    /// active tool (`:3,` → the `3`).
    DblText(&'static str),
    /// Double-click the first cell of this text inside the active tool.
    DblOn(&'static str),
    /// Click the first cell of this text inside the active tool (a Map
    /// tree row, U9).
    On(&'static str),
    /// Click the open menu's row whose label starts with this.
    MenuRow(&'static str),
    /// Click the backdrop of the open overlay.
    Backdrop,
    /// Click Recast's attempt `n` (0 the first) on the top line.
    Attempt(usize),
    /// Click the ▶ arrow of the Map tree row the step lights (EG5).
    AnchorArrow,
    /// Let the engine answer (a cast, a scan).
    Wait,
}

/// The gestures of chapter `id`'s step `si` (0-based) by mouse; a Look
/// step is its `[ Next ]` and is not listed.
fn plan(id: &str, si: usize, wide: bool) -> Vec<G> {
    use G::*;
    match (id, si) {
        ("look-around", 2) => vec![OtherRow],
        ("look-around", 4) => vec![Act("app.help")],
        // QA-2300: the card keeps the help's rows clear; at 80×24 the help
        // fills the screen, so its own ` Esc close ` is the click.
        ("look-around", 5) => vec![Act("nav.cancel")],
        ("traffic", 0) => vec![Act("history.filter.5xx")],
        ("traffic", 1) => vec![Row("/api/v1/export"), Act("traffic.peek")],
        ("traffic", 4) => vec![DblRow("/api/v1/export")],
        ("traffic", 5) => vec![Act("view.raw"), Act("view.brief")],
        ("traffic", 6) => vec![Act("nav.cancel"), Act("history.filter.clear")],
        ("getting-around", 0) => vec![Act("shell.go_menu")],
        ("getting-around", 1) => vec![Act("lens.map")],
        ("getting-around", 3) => vec![Act("shell.go_menu"), Act("lens.traffic")],
        ("getting-around", 4) => vec![Act("leader.open"), Backdrop],
        ("getting-around", 5) => vec![Act("app.palette"), Backdrop],
        // U9: the Map chapter.
        ("map", 1) => vec![Act("mouse.target_toggle")],
        // EG5: the method step opens `/api/v1/users/42` by its arrow.
        ("map", 3) => vec![AnchorArrow],
        ("map", 4) => vec![On("cart")],
        ("map", 5) => vec![DblAnchor],
        // EG5: step 7 is the Facts Look (its `[ Next ]`).
        ("map", 8) => vec![Act("map.show_in_traffic")],
        ("recast", 0) => vec![Row("/api/v1/cart")],
        ("recast", 1) => vec![Act("recast.send_to"), Act("recast.switch_to")],
        ("recast", 2) => vec![Act("recast.cast"), Wait],
        ("recast", 3) => vec![DblText(":3,"), Type("-3"), Act("recast.cast"), Wait],
        // QA-2305: the step back is a Do, a Look on attempt 1 after it.
        ("recast", 5) => vec![Attempt(0)],
        ("recast", 8) => vec![
            Act("app.palette"),
            Type("create finding"),
            Act("findings.create_from"),
            Wait,
        ],
        ("insertion-points", 0) => vec![DblRow("/search?q=hexe")],
        ("insertion-points", 1) => vec![Act("insertion.toggle")],
        ("insertion-points", 2) => vec![Act("insertion.next")],
        ("insertion-points", 3) => vec![HoverAnchor],
        // QA-2302: the checks open in the Scan chapter (a click on the
        // point), and the next step runs the lit one.
        ("scan", 0) => vec![Anchor],
        ("scan", 1) => vec![Anchor, Wait],
        ("scan", 3) if wide => vec![Anchor, Wait],
        // Below 150 columns the scan's chip is in the status line, where
        // the tutorial's own line offers the step's key.
        ("scan", 3) => vec![Act("scanner.show"), Wait],
        ("scan", 4) => vec![DblAnchor, Wait],
        ("scan", 6) => vec![
            Act("app.palette"),
            Type("create finding"),
            Act("findings.create_from"),
            Wait,
            Act("shell.go_menu"),
            Act("findings.show"),
            Wait,
        ],
        ("settings", 0) => vec![Act("shell.go_menu"), Act("settings.show")],
        // QA-2301: the whole word, applied with Enter.
        ("settings", 1) => vec![Act("nav.search"), Type("theme\n")],
        ("settings", 2) => vec![DblOn("Theme"), MenuRow("light")],
        _ => Vec::new(),
    }
}

/// The lit anchor's rect.
fn anchor(app: &App) -> Option<Rect> {
    app.hits()
        .notes_for(TUTORIAL_NOTE)
        .find_map(|(slot, n)| match (slot, n) {
            (ANCHOR_SLOT, LayoutNote::Area(r)) if r.width > 0 => Some(r),
            _ => None,
        })
}

/// A cell of `rect` where the frame's hit test lands on `want` (the
/// callout may cover part of it), or its first cell when `want` is `None`
/// and a cell not under the callout.
fn cell_in(app: &App, rect: Rect, want: Option<&HitTarget>) -> Option<(u16, u16)> {
    let hits = app.hits();
    for y in rect.top()..rect.bottom() {
        for x in rect.left()..rect.right() {
            let at = hits.hit(x, y);
            match want {
                Some(w) if at == Some(w) => return Some((x, y)),
                None if !matches!(at, Some(HitTarget::Overlay) | None) => return Some((x, y)),
                _ => {}
            }
        }
    }
    None
}

/// The cell of the visible control running `id`.
fn control(app: &App, id: &str) -> Option<(u16, u16)> {
    let m = ActionMatcher::parse(id).ok()?;
    // A menu row (the context menu's rows carry their action in the menu).
    if let Some(Overlay::Menu(menu)) = &app.state.overlay {
        for (li, level) in menu.levels().iter().enumerate() {
            for (ri, e) in level.entries.iter().enumerate() {
                if let crate::menu::Entry::Item(it) = e {
                    if m.matches(&it.action) && e.enabled() {
                        let t = HitTarget::MenuRow { level: li, row: ri };
                        if let Some(c) = find_target(app, &t) {
                            return Some(c);
                        }
                    }
                }
            }
        }
    }
    // A palette row.
    if let Some(Overlay::Palette(p)) = &app.state.overlay {
        for (i, e) in p.entries().iter().enumerate() {
            if m.matches(&e.action) {
                if let Some(c) = find_target(app, &HitTarget::PaletteRow(i)) {
                    return Some(c);
                }
            }
        }
    }
    let action_of = |t: &HitTarget| match t {
        HitTarget::Button(a) | HitTarget::ReleaseButton(a) => Some((**a).clone()),
        HitTarget::Label { press, .. } => Some((**press).clone()),
        _ => None,
    };
    // Lowered: a control placed as a tree node is its gesture here.
    let regions: Vec<(Rect, HitTarget)> =
        app.hits().lowered().map(|(r, t)| (r, t.clone())).collect();
    regions
        .iter()
        .rev()
        .filter(|(_, t)| action_of(t).is_some_and(|a| m.matches(&a)))
        .find_map(|(r, t)| cell_in(app, *r, Some(t)))
}

/// The cell of the open menu's row whose label starts with `label`.
fn menu_row(app: &App, label: &str) -> Option<(u16, u16)> {
    let Some(Overlay::Menu(menu)) = &app.state.overlay else {
        return None;
    };
    menu.levels().iter().enumerate().find_map(|(li, level)| {
        level.entries.iter().enumerate().find_map(|(ri, e)| {
            e.label()
                .trim_start()
                .starts_with(label)
                .then(|| find_target(app, &HitTarget::MenuRow { level: li, row: ri }))
                .flatten()
        })
    })
}

/// A cell where the hit test lands on `t`.
fn find_target(app: &App, t: &HitTarget) -> Option<(u16, u16)> {
    let regions: Vec<Rect> = app
        .hits()
        .lowered()
        .filter(|(_, x)| *x == t)
        .map(|(r, _)| r)
        .collect();
    regions.into_iter().find_map(|r| cell_in(app, r, Some(t)))
}

/// The rect of the Traffic row of `path`.
fn row_of(app: &App, path: &str) -> Option<(u16, u16)> {
    let facts = app
        .state
        .active_tool()
        .map(crate::tools::tutorial_facts_of)?;
    let ids: Vec<u64> = facts
        .list
        .and_then(|l| l.rows)
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.path.starts_with(path))
        .filter_map(|r| r.id)
        .collect();
    let rect = app.hits().named().iter().rev().find_map(|(r, n)| match n {
        crate::tutorial::anchor::Region::Row(id) if ids.contains(id) => Some(*r),
        _ => None,
    })?;
    cell_in(app, rect, None)
}

/// The cell of the Traffic row of `path`, the wheel turned over the list
/// until it is on screen (as a user scrolls to it).
fn scrolled_to(app: &mut App, path: &str) -> Option<(u16, u16)> {
    for turn in 0..16 {
        if let Some(c) = row_of(app, path) {
            return Some(c);
        }
        let list = app
            .hits()
            .named()
            .iter()
            .find(|(_, n)| *n == crate::tutorial::anchor::Region::List)
            .map(|(r, _)| *r)?;
        let (x, y) = cell_in(app, list, None)?;
        // Down first, then all the way up again.
        app.wheel(x, y, if turn < 6 { 2 } else { -2 });
        app.settle();
    }
    None
}

/// A clickable list row that is not the selected one.
fn other_row(app: &App) -> Option<(u16, u16)> {
    let selected = app
        .hits()
        .named()
        .iter()
        .find(|(_, n)| *n == crate::tutorial::anchor::Region::SelectedRow)
        .map(|(r, _)| *r);
    let rows: Vec<(Rect, HitTarget)> = app
        .hits()
        .lowered()
        .filter(|(r, t)| matches!(t, HitTarget::Row { .. }) && selected.is_none_or(|s| s.y != r.y))
        .map(|(r, t)| (r, t.clone()))
        .collect();
    rows.into_iter()
        .find_map(|(r, t)| cell_in(app, r, Some(&t)))
}

/// The first cell of `text` inside the active tool's panes.
fn text_cell(app: &App, text: &str) -> Option<(u16, u16)> {
    let tool = app.state.active;
    for (y, line) in app.screen().lines().enumerate() {
        let y = u16::try_from(y).ok()?;
        for (byte, _) in line.match_indices(text) {
            let x = unicode_width::UnicodeWidthStr::width(line.get(..byte).unwrap_or(""));
            let x = u16::try_from(x).ok()?;
            if app
                .hits()
                .hit(x, y)
                .and_then(HitTarget::pane)
                .is_some_and(|(t, _)| t == tool)
            {
                return Some((x, y));
            }
        }
    }
    None
}

/// The lit Map tree row's arrow, while that row is drawn closed (a click
/// opens it).
fn anchor_arrow(app: &App) -> Option<(u16, u16)> {
    let y = anchor(app)?.y;
    let line = app.screen().lines().nth(usize::from(y))?.to_owned();
    if !line.contains('▶') {
        return None;
    }
    app.hits()
        .lowered()
        .rev()
        .find(|(r, t)| {
            r.y == y
                && matches!(t, HitTarget::Button(a)
                    if matches!(**a, Action::Target(crate::action::TargetCmd::ToggleRow(_))))
        })
        .map(|(r, _)| (r.x, r.y))
}

/// True once `g`'s target is on the drawn frame (or listed, for a row the
/// wheel scrolls to). The targets a surface loads off the UI thread (the
/// lit anchor, a Map tree row, a history row) may land a few frames after
/// the step came on; the run waits for them as a user would look.
fn ready(app: &App, g: G) -> bool {
    match g {
        G::Anchor | G::DblAnchor | G::HoverAnchor => {
            anchor(app).is_some_and(|r| cell_in(app, r, None).is_some())
        }
        G::AnchorArrow => anchor_arrow(app).is_some(),
        G::On(t) | G::DblOn(t) | G::DblText(t) => text_cell(app, t).is_some(),
        G::Row(p) | G::DblRow(p) => app
            .state
            .active_tool()
            .and_then(|t| crate::tools::tutorial_facts_of(t).list.and_then(|l| l.rows))
            .is_some_and(|rows| rows.iter().any(|r| r.path.starts_with(p))),
        G::Act(_)
        | G::OtherRow
        | G::Type(_)
        | G::MenuRow(_)
        | G::Backdrop
        | G::Attempt(_)
        | G::Wait => true,
    }
}

/// Runs one gesture; the reason when its target is not on screen.
async fn gesture(app: &mut App, rig: &mut RealEngine, g: G) -> Result<(), String> {
    let miss = |what: &str| Err(format!("{g:?}: {what} not on screen"));
    match g {
        G::Anchor | G::DblAnchor | G::HoverAnchor => {
            let Some(r) = anchor(app) else {
                return miss("the anchor");
            };
            let Some((x, y)) = cell_in(app, r, None) else {
                return miss("an uncovered cell of the anchor");
            };
            match g {
                G::Anchor => app.click(x, y),
                G::DblAnchor => app.dbl(x, y),
                _ => app.hover(x, y),
            };
        }
        G::Act(id) => match control(app, id) {
            Some((x, y)) => {
                app.click(x, y);
            }
            None => return miss(&format!("a control for `{id}`")),
        },
        G::OtherRow => match other_row(app) {
            Some((x, y)) => {
                app.click(x, y);
            }
            None => return miss("another row"),
        },
        G::Row(p) | G::DblRow(p) => match scrolled_to(app, p) {
            Some((x, y)) if matches!(g, G::Row(_)) => {
                app.click(x, y);
            }
            Some((x, y)) => {
                app.dbl(x, y);
            }
            None => return miss(&format!("the row {p}")),
        },
        G::Type(t) => {
            app.type_text(t);
        }
        G::DblText(t) => match text_cell(app, t) {
            // The token after the punctuation (`:3,` → the `3`).
            Some((x, y)) => {
                app.dbl(x + 1, y);
            }
            None => return miss(&format!("the text {t:?}")),
        },
        G::DblOn(t) => match text_cell(app, t) {
            Some((x, y)) => {
                app.dbl(x, y);
            }
            None => return miss(&format!("the text {t:?}")),
        },
        G::On(t) => match text_cell(app, t) {
            Some((x, y)) => {
                app.click(x, y);
            }
            None => return miss(&format!("the text {t:?}")),
        },
        G::MenuRow(label) => match menu_row(app, label) {
            Some((x, y)) => {
                app.click(x, y);
            }
            None => return miss(&format!("the menu row {label:?}")),
        },
        G::Attempt(n) => {
            let want = Action::RecastHistorySelect(Some(n));
            let found: Vec<(Rect, HitTarget)> = app
                .hits()
                .lowered()
                .filter(|(_, t)| match t {
                    HitTarget::Button(a) | HitTarget::ReleaseButton(a) => **a == want,
                    HitTarget::Label { press, .. } => **press == want,
                    _ => false,
                })
                .map(|(r, t)| (r, t.clone()))
                .collect();
            match found.iter().find_map(|(r, t)| cell_in(app, *r, Some(t))) {
                Some((x, y)) => {
                    app.click(x, y);
                }
                None => return miss(&format!("attempt {}", n + 1)),
            }
        }
        G::Backdrop => match find_target(app, &HitTarget::Backdrop) {
            Some((x, y)) => {
                app.click(x, y);
            }
            None => return miss("the backdrop"),
        },
        G::AnchorArrow => match anchor_arrow(app) {
            Some((x, y)) => {
                app.click(x, y);
            }
            None => return miss("the lit row's arrow"),
        },
        G::Wait => {}
    }
    settle(app, rig).await;
    Ok(())
}

/// Plays every chapter at `w`×`h` by mouse; the failures.
async fn play_by_mouse(w: u16, h: u16) -> Vec<String> {
    let data = model::builtin().unwrap_or_else(|| panic!("the tutorial data does not load"));
    let (mut app, mut rig) = fixture_with(w, h, None).await;
    let mut bad = Vec::new();
    let wide = w >= crate::shell::levels::TWO_COLUMNS;
    'chapters: for (ci, ch) in data.chapters.iter().enumerate() {
        // The map's chapter row (a click there runs this).
        app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
        settle(&mut app, &mut rig).await;
        for (si, step) in ch.steps.iter().enumerate() {
            let at = format!("{w}x{h} {} step {}", ch.id, si + 1);
            let on = app.state.tutorial.runner.as_ref().and_then(|r| r.at);
            if on.map(|a| (a.chapter, a.step)) != Some((ci, si)) {
                let done = app
                    .state
                    .tutorial
                    .runner
                    .as_ref()
                    .is_some_and(|r| r.completed.contains(&(ci, si)));
                if done {
                    continue;
                }
                bad.push(format!("{at}: not on this step ({on:?})"));
                continue 'chapters;
            }
            let step = match &step.wide {
                Some(s) if wide => s.as_ref(),
                _ => step,
            };
            let gestures = if step.kind == Kind::Look {
                vec![G::Act("tutorial.next")]
            } else {
                plan(&ch.id, si, w >= 150)
            };
            if gestures.is_empty() {
                bad.push(format!("{at}: no mouse plan"));
                continue 'chapters;
            }
            for g in gestures {
                // Bounded: a target that never comes fails below with its
                // reason.
                wait_drawn(&mut app, &mut rig, |a| ready(a, g)).await;
                let r = gesture(&mut app, &mut rig, g).await;
                if std::env::var_os("HEXE_MOUSE_DEBUG").is_some() {
                    eprintln!("== {at} after {g:?}\n{}", app.screen());
                }
                if let Err(e) = r {
                    bad.push(format!("{at}: {e}\n{}", app.screen()));
                    continue 'chapters;
                }
                // A cast or a scan: wait until the engine answered.
                if matches!(g, G::Wait) {
                    let deadline = std::time::Instant::now() + LOADED_WAIT;
                    while std::time::Instant::now() < deadline {
                        let still = app.state.tutorial.runner.as_ref().and_then(|r| r.at)
                            == Some(crate::tutorial::Position {
                                chapter: ci,
                                step: si,
                            });
                        if !still {
                            break;
                        }
                        app.pump(&mut rig, Duration::from_millis(100)).await;
                        app.tick(100);
                        app.settle();
                    }
                }
            }
            let r = app.state.tutorial.runner.as_ref();
            let completed = r.is_some_and(|r| r.completed.contains(&(ci, si)));
            let forced = r.is_some_and(|r| r.forced.contains(&(ci, si)));
            if !completed || forced {
                bad.push(format!(
                    "{at}: not completed by mouse (forced {forced})\n{}",
                    app.screen()
                ));
                continue 'chapters;
            }
        }
        // The closing line's `[ Next ]` (the last chapter's ends the run).
        if ci + 1 < data.chapters.len() {
            if let Err(e) = gesture(&mut app, &mut rig, G::Act("tutorial.next")).await {
                bad.push(format!("{} closing: {e}", ch.id));
            }
        }
    }
    // Never a key: the only chords the run pressed are typed text.
    let keys: Vec<String> = app
        .actions()
        .iter()
        .filter(|a| {
            matches!(
                a,
                Action::Tutorial(TutorialCmd::ShowMe | TutorialCmd::TakeBack)
            )
        })
        .map(|a| a.id().to_owned())
        .collect();
    if !keys.is_empty() {
        bad.push(format!("{w}x{h}: ran {keys:?}"));
    }
    rig.shutdown(Duration::from_secs(3)).await;
    bad
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_chapter_plays_by_mouse_at_160x45() {
    let bad = play_by_mouse(160, 45).await;
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_chapter_plays_by_mouse_at_80x24() {
    let bad = play_by_mouse(80, 24).await;
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
}
