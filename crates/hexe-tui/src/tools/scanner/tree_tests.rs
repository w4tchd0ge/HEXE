//! ST5: the Scans view's semantic tree (`tree.rs`, schema in
//! `docs/ux/scanner-issues.md` "Tree schema"): tree snapshots, the chain
//! the dispatcher reads from the focus path (the pane chain exactly),
//! key parity, no agent exposure, and the layout map the frame fills
//! (every click region is a node).

use hexe_core::tree::AgentExposure;

use super::q5_tests::{lens_app_with, open_form, q5_tool};
use super::Scanner;
use crate::action::Action;
use crate::hit::HitTarget;
use crate::keymap::{Context, Keymap};
use crate::testkit::App;
use crate::tools::{ToolId, ToolView};
use crate::tree::{snapshot, TreeBuilder};

fn scanner(app: &App) -> &Scanner {
    match app
        .state
        .tools
        .get(ToolId::Scanner.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Scanner>())
    {
        Some(s) => s,
        None => panic!("no scanner"),
    }
}

/// The tree as the dispatcher reads it, checked like every ported lens.
fn checked(app: &App) -> String {
    let s = scanner(app);
    let lens = s.tree();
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
            assert_eq!(a.agent, AgentExposure::Never, "{} is agent-exposed", a.name);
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
    assert_eq!(chain, s.focus_chain(), "chain from the focus path");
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

/// Every click region the view draws is a node with the press it had.
fn all_nodes(name: &str, app: &App) {
    let hits = app.hits();
    let tab = ToolId::Scanner.tab();
    let (_, h) = app.size();
    for (r, t) in hits.regions() {
        // The shell's chrome: the stats bar, context line, status line.
        if r.y + 1 >= h || r.y <= app.state.context_row() {
            continue;
        }
        let bare = match t {
            HitTarget::Button(a) | HitTarget::ReleaseButton(a) => {
                matches!(**a, Action::Scanner(_)) && hits.layout().iter().all(|(at, _, _)| at != r)
            }
            HitTarget::Row { tool, .. } | HitTarget::Pane { tool, .. } => {
                *tool == tab && !hits.layout().iter().any(|(at, _, _)| at == r)
            }
            _ => false,
        };
        assert!(!bare, "{name}: {t:?} at {r:?} is not a node");
    }
}

#[test]
fn tree_empty() {
    let app = lens_app_with(Scanner::default(), 120, 40);
    insta::assert_snapshot!("tree__scanner__empty", checked(&app));
    all_nodes("empty", &app);
}

#[test]
fn tree_tasks_and_issues() {
    let mut app = lens_app_with(super::tests::populated(), 120, 40);
    app.settle();
    insta::assert_snapshot!("tree__scanner__issues", checked(&app));
    all_nodes("populated", &app);
    // The Issues pane focused: its list holds the focus, the chain follows.
    app.act(Action::FocusNext);
    app.settle();
    checked(&app);
    all_nodes("issues focused", &app);
    // The detail viewer focused.
    app.act(Action::FocusNext);
    app.settle();
    checked(&app);
    all_nodes("detail focused", &app);
}

#[test]
fn tree_reloaded_tasks() {
    let app = lens_app_with(q5_tool(), 120, 40);
    insta::assert_snapshot!("tree__scanner__tasks", checked(&app));
    all_nodes("tasks", &app);
    let app = lens_app_with(q5_tool(), 80, 24);
    checked(&app);
    all_nodes("tasks 80x24", &app);
}

#[test]
fn tree_rerun_form() {
    let mut tool = q5_tool();
    open_form(&mut tool);
    let app = lens_app_with(tool, 120, 40);
    let tree = checked(&app);
    assert_eq!(scanner(&app).focus_chain(), vec![Context::TextInput]);
    insta::assert_snapshot!("tree__scanner__rerun_form", tree);
    all_nodes("form", &app);
    // Each field, button and the form itself are placed as their nodes.
    let placed: Vec<_> = app.hits().layout().iter().map(|(_, id, _)| *id).collect();
    assert!(placed.contains(&super::tree::Ids::form()));
    assert!(placed.contains(&super::tree::Ids::form_button(0)));
    assert!(placed.contains(&super::tree::Ids::field(super::form::Field::Check)));
}
