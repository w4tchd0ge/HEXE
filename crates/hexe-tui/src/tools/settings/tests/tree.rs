//! ST5: the Settings tab's semantic tree (`tree.rs`, schema in
//! `docs/ux/settings.md` "Tree schema"): tree snapshots, the chain the
//! dispatcher reads from the focus path (the pane chain exactly), key
//! parity, no agent exposure, and the layout map the frame fills (every
//! pane, row and button is a node).

use hexe_core::tree::{AgentExposure, Origin};

use super::*;
use crate::hit::HitTarget;
use crate::keymap::Keymap;
use crate::tools::settings::rules_actions::RulesCmd;
use crate::tools::ToolView;
use crate::tree::{snapshot, TreeBuilder};

fn settings(app: &App) -> &Settings {
    match app
        .state
        .tools
        .get(ToolId::Settings.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Settings>())
    {
        Some(s) => s,
        None => panic!("no settings"),
    }
}

/// The tree as the dispatcher reads it, checked like every ported lens.
fn checked(app: &App) -> String {
    let t = settings(app);
    let lens = t.tree();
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
        assert_eq!(n.label.origin, Origin::Hexe, "label of {:?}", n.key);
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
    assert_eq!(chain, t.focus_chain(), "chain from the focus path");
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

/// Every pane, row and button the tab draws is a node with the press it
/// had (the frame after a button first appears).
fn all_nodes(name: &str, app: &App) {
    let hits = app.hits();
    let tab = ToolId::Settings.tab();
    let (_, h) = app.size();
    let placed = |r: &ratatui::layout::Rect| hits.layout().iter().any(|(at, _, _)| at == r);
    for (r, t) in hits.regions() {
        // The shell's own chrome: the stats bar, context line, status line.
        if r.y + 1 >= h || r.y < 2 {
            continue;
        }
        let bare = match t {
            HitTarget::Button(a) | HitTarget::ReleaseButton(a) => {
                matches!(
                    **a,
                    Action::Settings(_) | Action::Rules(_) | Action::Tutorial(_)
                ) && !placed(r)
            }
            HitTarget::Row { tool, .. } | HitTarget::Pane { tool, .. } => {
                *tool == tab && !placed(r)
            }
            _ => false,
        };
        assert!(!bare, "{name}: {t:?} at {r:?} is not a node");
    }
}

#[test]
fn tree_sections() {
    let dir = dir_with(None);
    let (app, _fake) = app_on(dir.path(), 120, 40);
    insta::assert_snapshot!("tree__settings__sections", checked(&app));
    all_nodes("sections", &app);
}

#[test]
fn tree_display_section_focused() {
    let dir = dir_with(None);
    let (mut app, _fake) = app_on(dir.path(), 120, 40);
    open(&mut app, SectionId::Display);
    app.settle();
    insta::assert_snapshot!("tree__settings__display", checked(&app));
    all_nodes("display", &app);
}

#[test]
fn typing_a_value_and_the_keymap_section_keep_the_chain() {
    let dir = dir_with(None);
    let (mut app, _fake) = app_on(dir.path(), 120, 40);
    open(&mut app, SectionId::Keymap);
    app.act(Action::FocusNext);
    app.settle();
    checked(&app);
    all_nodes("keymap", &app);
    app.keys("/");
    app.settle();
    checked(&app);
    open(&mut app, SectionId::Proxy);
    app.act(Action::FocusNext);
    app.keys("enter");
    app.settle();
    checked(&app);
    all_nodes("proxy", &app);
}

#[test]
fn the_rule_form_is_a_modal_dialog_in_the_tree() {
    let (mut app, _fake, _d) = super::rules::rules_app(100, 30, super::rules::SWAP);
    app.act(Action::Rules(RulesCmd::Add));
    app.settle();
    let tree = checked(&app);
    assert!(tree.contains("Dialog"), "{tree}");
    app.keys("tab");
    app.settle();
    checked(&app);
}

/// A click on a footer button still works, through its node.
#[test]
fn a_button_click_runs_through_its_node() {
    let dir = dir_with(None);
    let (mut app, fake) = app_on(dir.path(), 80, 24);
    open(&mut app, SectionId::Display);
    let (x, y) = app.find_text("[x] on");
    assert!(
        matches!(app.hits().hit(x + 1, y), Some(HitTarget::Button(_))),
        "the toggle"
    );
    let raw = app
        .hits()
        .regions()
        .iter()
        .rev()
        .find(|(r, _)| r.contains(ratatui::layout::Position::new(x + 1, y)))
        .map(|(_, t)| t.clone());
    assert!(matches!(raw, Some(HitTarget::Node(_))), "{raw:?}");
    app.click(x + 1, y);
    fake.run(&mut app);
    assert!(file(dir.path()).contains("set_title = false"));
}
