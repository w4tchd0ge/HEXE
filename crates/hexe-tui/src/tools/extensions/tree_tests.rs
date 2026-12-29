//! ST5: the Extensions tab's semantic tree (`tree.rs`, schema in
//! `docs/ux/extensions.md` "Tree schema"): tree snapshots, the chain the
//! dispatcher reads from the focus path (the pane chain exactly), key
//! parity, no agent exposure, and the layout map the frame fills (every
//! click region is a node).

use hexe_core::tree::{AgentExposure, Origin};

use super::tests::{crowded, listed, long_plugin, sample_rows};
use super::Extensions;
use crate::action::Action;
use crate::hit::HitTarget;
use crate::keymap::{Context, Keymap};
use crate::testkit::App;
use crate::tools::{ToolId, ToolView};
use crate::tree::{snapshot, TreeBuilder};

fn ext(app: &App) -> &Extensions {
    match app
        .state
        .tools
        .get(ToolId::Extensions.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Extensions>())
    {
        Some(e) => e,
        None => panic!("no extensions"),
    }
}

/// The tree as the dispatcher reads it, checked like every ported lens.
fn checked(app: &App) -> String {
    let e = ext(app);
    let lens = e.tree();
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
    assert_eq!(chain, e.focus_chain(), "chain from the focus path");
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

/// Every click region the tab draws is a node with the press it had.
fn all_nodes(name: &str, app: &App) {
    let hits = app.hits();
    let tab = ToolId::Extensions.tab();
    let (w, h) = app.size();
    for (r, t) in hits.regions() {
        // The shell's chrome: the stats bar, context line, status line and
        // the left panel.
        let panel = r.right() <= app.state.panel_cols(w);
        if panel || r.y + 1 >= h || r.y <= app.state.context_row() {
            continue;
        }
        let bare = match t {
            HitTarget::Button(a) => {
                !matches!(
                    **a,
                    Action::Shell(_) | Action::GoLens(_) | Action::SelectTab(_)
                ) && hits.layout().iter().all(|(at, _, _)| at != r)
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
fn tree_list() {
    let app = listed(120, 30, sample_rows(), 1);
    insta::assert_snapshot!("tree__extensions__list", checked(&app));
    all_nodes("list", &app);
}

#[test]
fn tree_detail_focused_with_buttons() {
    let mut app = long_plugin(120, 40, None);
    app.keys("tab");
    app.settle();
    insta::assert_snapshot!("tree__extensions__detail", checked(&app));
    all_nodes("detail", &app);
    // The buttons the frame placed are the dispatcher's controls.
    assert!(!ext(&app).controls.is_empty(), "no Details buttons kept");
}

#[test]
fn crowded_detail_keeps_its_view_rows_as_nodes() {
    let app = crowded(100, 30);
    checked(&app);
    all_nodes("crowded", &app);
}

#[test]
fn empty_tab() {
    let mut app = App::sized(80, 24);
    app.lens();
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    app.settle();
    insta::assert_snapshot!("tree__extensions__empty", checked(&app));
}
