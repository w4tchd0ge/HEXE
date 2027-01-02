//! Jump mode over every capture scenario (`docs/ux/jump.md`), so a new
//! view is checked the day it gets a scenario. For each one:
//!
//! - every `FOCUSABLE` node on screen has a label (a node records where it
//!   is drawn; a pane that holds the focus for its parts has the label of
//!   the pane), and each label stands on a cell of its own target,
//! - labels are prefix-free and nothing moves: every other cell keeps its
//!   character, and `Esc` gives the frame back,
//! - landing on a row clicks it and landing on a button runs nothing, and
//! - what landing runs at once is on the reviewed list ([`GOES`]).

use std::collections::BTreeSet;
use std::panic::{self, AssertUnwindSafe};

use hexe_core::tree::{NodeState, Role};
use ratatui::layout::Rect;

use super::{quiet_panics, runtime, scenarios, App};
use crate::action::Action;
use crate::hit::HitTarget;
use crate::jump::{Jump, JumpCmd, Labelled, Landing};

/// Every action a label runs at once, over all scenarios. Each one shows a
/// view, a tab or a field, or picks a list's entry: none sends, stores or
/// deletes anything or changes the scope. Add to it only after checking.
const GOES: &[&str] = &[
    "apprentice.show",
    "bench.open.1",
    "bench.open.2",
    "bench.open.3",
    "cast_settings.view_options",
    "cast_settings.view_request",
    "cast_settings.view_response",
    "cast_settings.view_selection",
    "extensions.show",
    "findings.show",
    "findings.view_next",
    "findings.view_prev",
    "history.all_hosts",
    "history.filter.last",
    "history.filter.since",
    "history.host",
    "lens.held",
    "lens.jobs",
    "lens.map",
    "lens.signals",
    "lens.traffic",
    "message.request",
    "message.response",
    "messages.show",
    "mouse.find PaneFind { response: false, cmd: Open }",
    "mouse.find PaneFind { response: true, cmd: Open }",
    "mouse.find PaneFind { response: true, cmd: ReplaceField }",
    "mouse.message_view MessageView { response: false, view: Brief }",
    "mouse.message_view MessageView { response: false, view: Hex }",
    "mouse.message_view MessageView { response: false, view: Pretty }",
    "mouse.message_view MessageView { response: false, view: Raw }",
    "mouse.message_view MessageView { response: true, view: Decoded }",
    "mouse.message_view MessageView { response: true, view: Hex }",
    "mouse.message_view MessageView { response: true, view: Pretty }",
    "mouse.message_view MessageView { response: true, view: Raw }",
    "mouse.recast_group_dialog RecastGroup(Press(Field()))",
    "mouse.recast_group_dialog RecastGroup(Press(Row()))",
    "mouse.recast_tab RecastSelectTab()",
    "mouse.replay_field Replay(FormField())",
    "mouse.response_decoded ResponseDecoded(false)",
    "mouse.response_decoded ResponseDecoded(true)",
    "mouse.ritual_section Ritual(Section(Attack))",
    "mouse.ritual_section Ritual(Section(Checks))",
    "mouse.ritual_section Ritual(Section(Options))",
    "mouse.ritual_section Ritual(Section(Point()))",
    "mouse.signals_return Signals(Return())",
    "mouse.signals_view Signals(InPane { pane: , action: PaneFind { response: false, cmd: Open } })",
    "mouse.transmuter_panel Transmuter(On { panel: , cmd: Find(Open) })",
    "proxy.show_history",
    "proxy.show_websockets",
    "recast.edit_target",
    "replay.show",
    "recast.history_select",
    "recast.search",
    "recast.switch_to",
    "render.raw",
    "ritual.edit_target",
    "settings.show",
    "setup.check",
    "setup.row",
    "shell.bench",
    "shell.view_menu",
    "signals.search",
    "tab.select.4",
    "tab.select.7",
    "tab.select.8",
    "tab.select.9",
    "terminal.select",
    "theme.palette_row",
    "traffic.peek",
    "transmuter.recipe.add_op",
    "tutorial.question_row",
    "view.brief",
    "view.hex",
    "view.pretty",
    "view.raw",
    "view.response_hex",
    "view.response_raw",
];

/// `action` as [`GOES`] lists it: its id, and for the clicks, whose ids
/// stand for many things, what it is without its numbers.
fn what(action: &Action) -> String {
    let id = action.id();
    if !id.starts_with("mouse.") {
        return id.to_owned();
    }
    let debug = format!("{action:?}");
    let plain: String = debug.chars().filter(|c| !c.is_ascii_digit()).collect();
    format!("{id} {plain}")
}

/// The labels on screen.
fn shown(app: &App) -> Vec<Labelled> {
    app.state
        .jump
        .as_ref()
        .map(|j| j.shown().to_vec())
        .unwrap_or_default()
}

/// The focusable nodes of `app`'s frame no label goes to.
fn unlabelled(app: &App, labels: &[Labelled]) -> Vec<String> {
    let Some(view) = app.state.window_view() else {
        return Vec::new();
    };
    let hits = app.hits();
    let mut out = Vec::new();
    // A window covers the view, and has no nodes of its own yet.
    if hits.windows() > 0 {
        return out;
    }
    for n in view.tree().preorder() {
        let s = n.state;
        if !s.contains(NodeState::FOCUSABLE)
            || s.contains(NodeState::HIDDEN)
            || s.contains(NodeState::DISABLED)
        {
            continue;
        }
        let rects: Vec<Rect> = hits
            .layout()
            .iter()
            .filter(|(_, id, _)| *id == n.id)
            .map(|(r, _, _)| *r)
            .collect();
        // An empty list that takes no click: nothing to go to.
        let own = HitTarget::Node(n.id);
        let empty = view.tree().children(n).is_empty() && hits.lower(&own) == &own;
        let inert = empty && matches!(n.role, Role::List | Role::Tree | Role::Table);
        if rects.is_empty() || inert {
            continue;
        }
        let holds = !matches!(
            n.role,
            Role::Button | Role::CheckBox | Role::Tab | Role::ListItem | Role::Row | Role::TreeItem
        );
        let found = labels.iter().any(|l| {
            l.target.node == Some(n.id)
                || rects.iter().any(|r| match l.target.landing {
                    // The pane it is in; its label may stand on the rule.
                    Landing::Pane(..) => holds && l.target.rect.contains(r.as_position()),
                    _ => r.contains(l.target.at),
                })
        });
        if !found {
            out.push(format!("{} {:?} {rects:?}", n.role.name(), n.label.text));
        }
    }
    out
}

/// The buttons in sight no label goes to: a region that takes a press, but
/// for headings, disabled controls and the marks on a row.
fn unlabelled_buttons(app: &App, labels: &[Labelled]) -> Vec<String> {
    let hits = app.hits();
    let last = app.size().1 - 1;
    let view = app.state.window_view();
    let mut out = Vec::new();
    for (rect, target) in hits.regions() {
        let press = matches!(
            hits.lower(target),
            HitTarget::Button(_) | HitTarget::ReleaseButton(_) | HitTarget::Label { .. }
        );
        let seen = hits.hit(rect.x, rect.y) == Some(hits.lower(target));
        if !press || !seen || rect.y >= last || rect.width <= 2 {
            continue;
        }
        let node = match target {
            HitTarget::Node(id) => view.as_ref().and_then(|v| v.tree().get(*id)),
            _ => None,
        };
        let exempt = node
            .is_some_and(|n| n.role == Role::ColumnHeader || n.state.contains(NodeState::DISABLED));
        // A node drawn in two pieces is one place.
        let found = labels.iter().any(|l| {
            rect.contains(l.target.at) || node.is_some_and(|n| l.target.node == Some(n.id))
        });
        if !exempt && !found {
            out.push(format!("{target} {rect:?}"));
        }
    }
    out
}

/// The characters on screen, by row.
fn rows(app: &App) -> Vec<Vec<String>> {
    let b = app.buffer();
    b.area()
        .rows()
        .map(|r| {
            r.columns()
                .filter_map(|c| b.cell(c.as_position()))
                .map(|c| c.symbol().to_owned())
                .collect()
        })
        .collect()
}

/// What is wrong with jump mode in `app`; adds what it runs to `goes`.
fn problems(app: &mut App, goes: &mut BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    let before = rows(app);
    app.act(Action::Jump(JumpCmd::Start));
    let labels = shown(app);
    if labels.is_empty() {
        // Only a window may have none (the palette with no match).
        let window = app.hits().windows() > 0;
        app.keys("esc");
        return if window {
            out
        } else {
            vec!["no labels".into()]
        };
    }
    out.extend(
        unlabelled(app, &labels)
            .into_iter()
            .map(|n| format!("no label for {n}")),
    );
    out.extend(
        unlabelled_buttons(app, &labels)
            .into_iter()
            .map(|n| format!("no label for the button {n}")),
    );
    for (i, a) in labels.iter().enumerate() {
        for b in labels.iter().skip(i + 1) {
            if a.label.starts_with(&b.label) || b.label.starts_with(&a.label) {
                out.push(format!("{} and {} clash", a.label, b.label));
            }
        }
        if let Landing::Go(act) = &a.target.landing {
            goes.insert(what(act));
        }
    }
    let during = rows(app);
    let status = before.len() - 1;
    for (y, (was, is)) in before.iter().zip(&during).enumerate().take(status) {
        for (x, (was, is)) in was.iter().zip(is).enumerate() {
            let label = labels.iter().any(|l| {
                let (lx, ly) = (usize::from(l.target.at.x), usize::from(l.target.at.y));
                ly == y && (lx..lx + l.label.len()).contains(&x)
            });
            if was != is && !label {
                out.push(format!("({x},{y}) was {was:?}, is {is:?}"));
            }
        }
    }
    app.keys("esc");
    if app.state.jump.is_some() {
        out.push("esc left the labels up".into());
    }
    if rows(app) != before {
        out.push("esc did not give the frame back".into());
    }
    // One row and one button: neither runs anything.
    let row = labels.iter().find(|l| l.target.landing == Landing::Click);
    let button = labels
        .iter()
        .find(|l| matches!(l.target.landing, Landing::Hold(_)));
    for l in [button, row].into_iter().flatten() {
        app.act(Action::Jump(JumpCmd::Start));
        let from = app.state.applied.len();
        let over = app.hits().windows();
        app.type_text(&l.label);
        let ran = app.state.applied.get(from..).unwrap_or_default();
        if !ran
            .iter()
            .all(|a| matches!(a, Action::Jump(_) | Action::Click(_)))
        {
            out.push(format!("landing on {:?} ran {ran:?}", l.target.name.text));
        }
        if app.hits().windows() != over {
            out.push(format!(
                "landing on {:?} opened a window",
                l.target.name.text
            ));
        }
        let held = matches!(app.state.jump, Some(Jump::Held(_)));
        if held != matches!(l.target.landing, Landing::Hold(_)) {
            out.push(format!("landing on {:?}: held {held}", l.target.name.text));
        }
        app.keys("esc");
        if !held {
            break;
        }
    }
    out
}

#[test]
fn every_place_on_every_screen_has_a_label() {
    let rt = runtime();
    let _guard = rt.enter();
    let prev = quiet_panics();
    let mut failures = Vec::new();
    let mut goes = BTreeSet::new();
    let mut walked = 0usize;
    for s in scenarios() {
        let name = format!("{}__{}", s.view, s.state);
        let run = panic::catch_unwind(AssertUnwindSafe(|| {
            let mut app = App::sized(120, 40);
            app.lens();
            (s.setup)(&mut app);
            app.resize(120, 40).settle();
            // The tutorial allows what its step teaches, nothing else.
            if app.state.tutorial.running() {
                return None;
            }
            let mut went = BTreeSet::new();
            Some((problems(&mut app, &mut went), went))
        }));
        match run {
            Ok(Some((found, went))) => {
                walked += 1;
                goes.extend(went);
                failures.extend(found.into_iter().map(|p| format!("{name}: {p}")));
            }
            Ok(None) => {}
            Err(_) => failures.push(format!("{name}: panicked")),
        }
    }
    panic::set_hook(prev);
    assert!(walked > 100, "only {walked} scenarios");
    let new = goes.iter().filter(|g| !GOES.contains(&g.as_str()));
    failures.extend(new.map(|g| format!("a label runs {g}, which nobody reviewed")));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
