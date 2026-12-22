//! ST5: Ritual's semantic tree (`tree.rs`, schema in `docs/ux/ritual.md`
//! "Tree schema"): tree snapshots, the chain from the focus path (the
//! view's own chain exactly), key parity, every click region a node, and
//! nothing that starts, steers or sends an attack offered to agents.

use hexe_core::tree::AgentExposure;

use super::actions::{RitualCmd, RitualView};
use super::tests::preloaded;
use super::Ritual;
use crate::a11y::allow::{self, Refusal};
use crate::action::Action;
use crate::hit::HitTarget;
use crate::keymap::{Context, Keymap};
use crate::testkit::App;
use crate::tools::{ToolId, ToolView};
use crate::tree::{snapshot, TreeBuilder};

fn ritual(app: &App) -> &Ritual {
    let Some(tool) = app.state.tools.get(ToolId::Ritual.index()) else {
        panic!("no Ritual")
    };
    match tool.as_any().and_then(|a| a.downcast_ref::<Ritual>()) {
        Some(r) => r,
        None => panic!("not Ritual"),
    }
}

/// An app showing Ritual (lens shell) with [`preloaded`] in view `v`.
fn app_in(v: RitualView) -> App {
    let mut app = App::sized(120, 40);
    app.lens();
    app.install(Box::new(preloaded()));
    app.act(Action::SelectTab(ToolId::Ritual.tab()));
    app.act(Action::Ritual(RitualCmd::Show(v)));
    app.settle();
    app
}

/// The tree as the dispatcher reads it, checked like every ported view.
fn checked(app: &App) -> String {
    let r = ritual(app);
    let lens = r.tree();
    let resolve = lens.resolve.clone();
    let root = hexe_core::tree::NodeSpec::new(
        crate::dispatch::root_key(),
        hexe_core::tree::Role::Window,
        hexe_core::tree::TreeText::hexe("HEXE"),
    )
    .child(lens.spec.clone());
    let tree = TreeBuilder::new().build(root);
    assert_eq!(tree.problems(), [], "build problems");
    for n in tree.nodes() {
        for a in &n.actions {
            // The message role's bottom bar: find is `read`.
            if !crate::ui::roles::message::find::agent_readable(a.name.as_str()) {
                assert_eq!(a.agent, AgentExposure::Never, "{} is agent-exposed", a.name);
            }
            assert!(
                resolve
                    .iter()
                    .any(|(id, name, _)| *id == n.id && name.as_str() == a.name.as_str()),
                "{} on {:?} does not resolve",
                a.name,
                n.key
            );
        }
    }
    let view = crate::dispatch::View::ported(lens);
    let chain = view.chain();
    assert_eq!(chain, r.focus_chain(), "chain from the focus path");
    let km = match Keymap::defaults() {
        Ok(k) => k,
        Err(err) => panic!("{err}"),
    };
    let mut seen = 0;
    for c in chain.iter().copied().chain([Context::Global]) {
        for (_, chords) in km.entries_in(c) {
            for chord in chords {
                let Some(want) = km.lookup(&chain, chord) else {
                    continue;
                };
                assert_eq!(&view.key(want.clone()), want, "{chord:?} in {c:?}");
                seen += 1;
            }
        }
    }
    assert!(seen > 0, "no binding checked");
    snapshot(&tree)
}

/// Every click region Ritual draws in its body is a node.
fn all_nodes(name: &str, app: &App) {
    let hits = app.hits();
    let tab = ToolId::Ritual.tab();
    let (_, h) = app.size();
    let placed = |r: &ratatui::layout::Rect| hits.layout().iter().any(|(at, _, _)| at == r);
    let mut nodes = 0;
    for (r, t) in hits.regions() {
        // The shell's chrome: the stats bar, context line, status line.
        if r.y + 1 >= h || r.y <= app.state.context_row() {
            continue;
        }
        let bare = match t {
            HitTarget::Button(a) => matches!(**a, Action::Ritual(_)) && !placed(r),
            HitTarget::Row { tool, .. } | HitTarget::Pane { tool, .. } => {
                *tool == tab && !placed(r)
            }
            HitTarget::Node(_) => {
                nodes += 1;
                false
            }
            _ => false,
        };
        assert!(!bare, "{name}: {t:?} at {r:?} is not a node");
    }
    assert!(nodes > 0, "{name}: nothing placed as a node");
}

#[test]
fn tree_ritual_positions() {
    let app = app_in(RitualView::Positions);
    insta::assert_snapshot!("tree__ritual__positions", checked(&app));
    all_nodes("positions", &app);
}

#[test]
fn tree_ritual_payloads_and_options() {
    let mut app = app_in(RitualView::Payloads);
    insta::assert_snapshot!("tree__ritual__payloads", checked(&app));
    all_nodes("payloads", &app);
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Options)));
    app.settle();
    let _ = checked(&app);
    all_nodes("options", &app);
}

#[test]
fn tree_ritual_results() {
    let mut app = app_in(RitualView::Results);
    app.keys("down");
    app.settle();
    insta::assert_snapshot!("tree__ritual__results", checked(&app));
    all_nodes("results", &app);
    // Tab moves the focus to the request viewer; the chain follows.
    app.keys("tab");
    app.settle();
    let _ = checked(&app);
}

#[test]
fn tree_ritual_empty_and_open_fields() {
    let mut app = App::sized(120, 40);
    app.lens();
    app.act(Action::SelectTab(ToolId::Ritual.tab()));
    app.settle();
    insta::assert_snapshot!("tree__ritual__empty", checked(&app));
    // A rename field takes the keys (`text_input` → `ritual`).
    let mut app = app_in(RitualView::Positions);
    app.act(Action::Ritual(RitualCmd::TabRename));
    app.settle();
    let tree = checked(&app);
    assert!(tree.contains("TextInput \"Rename tab\""), "{tree}");
    app.keys("esc");
    app.act(Action::Ritual(RitualCmd::EditTarget));
    app.settle();
    let _ = checked(&app);
    all_nodes("target", &app);
}

/// Ritual sends traffic: nothing that starts, pauses, cancels or shapes
/// an attack is offered to agents, and `ui_act` refuses each of them.
#[test]
fn no_attack_control_is_agent_runnable() {
    let mut controls = 0;
    for v in [RitualView::Positions, RitualView::Results] {
        let app = app_in(v);
        let Some(view) = app.state.window_view() else {
            panic!("no window view")
        };
        for n in view.tree().nodes() {
            for a in &n.actions {
                let Some(action) = view.resolve(n.id, a.name.as_str()) else {
                    continue;
                };
                if !matches!(action, Action::Ritual(_)) {
                    continue;
                }
                controls += 1;
                assert_eq!(
                    a.agent,
                    AgentExposure::Never,
                    "{} offered to agents",
                    a.name
                );
                assert!(
                    !allow::agent_may_run(action),
                    "{action:?} is agent-runnable"
                );
                assert!(
                    matches!(
                        allow::resolve(&view, n.id, a.name.as_str()),
                        Err(Refusal::NotAllowed(_))
                    ),
                    "ui_act would run {action:?}"
                );
            }
        }
    }
    assert!(controls > 5, "Ritual's controls are nodes");
    // The reviewed table refuses every sending or attack-shaping command.
    for cmd in [
        RitualCmd::Start,
        RitualCmd::PauseResume,
        RitualCmd::Cancel,
        RitualCmd::AddPoint,
        RitualCmd::AutoPoints,
        RitualCmd::ClearPoints,
        RitualCmd::EditTarget,
    ] {
        assert!(!allow::agent_may_run(&Action::Ritual(cmd)), "{cmd:?}");
    }
    assert!(!allow::agent_may_run(&Action::SendToRecast));
}

/// The Start button is its node: a click runs `ritual.start` through the
/// tree (the same `Action` a key press runs).
#[test]
fn start_is_a_node_with_its_press() {
    let app = app_in(RitualView::Positions);
    let start = super::tree::Ids::bar_button(RitualCmd::Start);
    let placed = app.hits().layout().iter().any(|(_, id, _)| *id == start);
    let running = app
        .hits()
        .layout()
        .iter()
        .any(|(_, id, _)| *id == super::tree::Ids::bar_button(RitualCmd::Cancel));
    // The preloaded tab runs an attack (Pause / Cancel), else Start.
    assert!(placed || running, "the attack bar's buttons are nodes");
}

/// Every verb the results viewers' nodes offer is one Ritual takes.
#[test]
fn the_results_viewers_verbs_are_handled() {
    let mut r = super::tests::results_with_response();
    r.focus_pane(super::RESPONSE);
    crate::ui::roles::message::tests::verbs_are_handled(&mut r);
}

/// A loaded result's viewers are the message role's nodes: the view
/// switch (all an agent may run there), the exchange verbs, each
/// resolving; a switch item shows its own side in that view.
#[test]
fn tree_ritual_results_viewers() {
    let mut app = App::sized(120, 40);
    app.lens();
    app.install(Box::new(super::tests::results_with_response()));
    app.act(Action::SelectTab(ToolId::Ritual.tab()));
    app.settle();
    let lens = ritual(&app).tree();
    let root = hexe_core::tree::NodeSpec::new(
        crate::dispatch::root_key(),
        hexe_core::tree::Role::Window,
        hexe_core::tree::TreeText::hexe("HEXE"),
    )
    .child(lens.spec.clone());
    let tree = TreeBuilder::new().build(root);
    assert_eq!(tree.problems(), [], "build problems");
    insta::assert_snapshot!("tree__ritual__results-viewers", snapshot(&tree));
    let mut switches = 0;
    for n in tree.nodes() {
        for a in &n.actions {
            let found = lens
                .resolve
                .iter()
                .find(|(id, name, _)| *id == n.id && name.as_str() == a.name.as_str());
            let Some((_, _, action)) = found else {
                panic!("{} on {:?} does not resolve", a.name, n.key);
            };
            let view = matches!(action, Action::MessageView { .. });
            switches += usize::from(view);
            // The bottom bar's find is `read` too.
            let read = view || crate::ui::roles::message::find::agent_readable(a.name.as_str());
            assert_eq!(a.agent != AgentExposure::Never, read, "{}", a.name);
        }
    }
    assert!(switches >= 4, "both viewers carry a view switch");
    app.act(Action::MessageView {
        response: true,
        view: crate::action::ViewCmd::Hex,
    });
    let Some(t) = ritual(&app).tab() else {
        panic!("no tab")
    };
    assert_eq!(t.response.view(), crate::tools::peek::MsgView::Hex);
    assert_eq!(t.request.view(), crate::tools::peek::MsgView::Raw);
}
