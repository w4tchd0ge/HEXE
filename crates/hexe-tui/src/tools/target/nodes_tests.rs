//! ST5: the Map lens's semantic tree (`nodes.rs`, schema in
//! `docs/ux/map.md` "Tree schema"): tree snapshots, the chain from the
//! focus path (the view's own chain exactly, in every view and with a
//! field or modal open), key parity, every click region a node, and
//! nothing offered to agents.

use hexe_core::tree::AgentExposure;

use super::Target;
use crate::a11y::allow;
use crate::action::{Action, TargetCmd};
use crate::hit::HitTarget;
use crate::keymap::{Context, Keymap};
use crate::shell::lens::LensView;
use crate::testkit::App;
use crate::tools::tab::TabId;
use crate::tools::{ToolId, ToolView};
use crate::tree::{snapshot, TreeBuilder};

fn target(app: &App) -> &Target {
    let Some(tool) = app.state.tools.get(ToolId::Target.index()) else {
        panic!("no Target")
    };
    match tool.as_any().and_then(|a| a.downcast_ref::<Target>()) {
        Some(t) => t,
        None => panic!("not Target"),
    }
}

/// An app on the Map lens's view `v` with the mock map.
fn app_on(v: LensView) -> App {
    let mut app = App::sized(120, 40);
    app.lens();
    app.install(Box::new(super::surface::tests::mock_target()));
    app.act(v.action());
    app.settle();
    app
}

/// The tree as the dispatcher reads it, checked like every ported view.
fn checked(app: &App) -> String {
    let t = target(app);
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
        for a in &n.actions {
            assert!(
                resolve
                    .iter()
                    .any(|(id, name, _)| *id == n.id && name.as_str() == a.name.as_str()),
                "{} on {:?} does not resolve",
                a.name,
                n.key
            );
            let Some((_, _, action)) = resolve
                .iter()
                .find(|(id, name, _)| *id == n.id && name.as_str() == a.name.as_str())
            else {
                continue;
            };
            if matches!(action, Action::Target(TargetCmd::UrlsSortBy(_))) {
                // A sort only reorders what the view shows (the lane B
                // decision: sort is Read); nothing else is offered.
                assert_eq!(a.agent, AgentExposure::Read, "{} sort not Read", a.name);
                continue;
            }
            assert_eq!(a.agent, AgentExposure::Never, "{} is agent-exposed", a.name);
            assert!(!allow::agent_may_run(action), "{action:?} agent-runnable");
        }
    }
    // The view as the app's dispatcher has it: with the Map's page on
    // the left bar (MAP-E2), whose host list may hold the focus.
    drop(lens);
    let view = match app.state.ui_view() {
        Some(v) => v,
        None => panic!("no view"),
    };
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

/// Every pane, row and Target button the lens draws is a node.
fn all_nodes(name: &str, app: &App) {
    let hits = app.hits();
    let tab = ToolId::Target.tab();
    let (_, h) = app.size();
    let placed = |r: &ratatui::layout::Rect| hits.layout().iter().any(|(at, _, _)| at == r);
    let mut nodes = 0;
    for (r, t) in hits.regions() {
        // The shell's chrome: the stats bar, context line, status line.
        if r.y + 1 >= h || r.y <= app.state.context_row() {
            continue;
        }
        let bare = match t {
            HitTarget::Button(a) | HitTarget::ReleaseButton(a) => {
                matches!(**a, Action::Target(_)) && !placed(r)
            }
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
fn tree_map_surface() {
    let mut app = app_on(LensView::Surface);
    insta::assert_snapshot!("tree__map__surface", checked(&app));
    all_nodes("surface", &app);
    // The card: Tab moves the focus there; the chain follows.
    app.keys("tab");
    app.settle();
    let _ = checked(&app);
    all_nodes("card", &app);
}

#[test]
fn tree_map_filter_open() {
    let mut app = app_on(LensView::Surface);
    app.act(Action::Search);
    app.settle();
    let tree = checked(&app);
    assert!(tree.contains("TextInput \"Filter\""), "{tree}");
}

#[test]
fn tree_map_scope_and_credentials() {
    let app = app_on(LensView::Scope);
    insta::assert_snapshot!("tree__map__scope", checked(&app));
    all_nodes("scope", &app);
    let app = app_on(LensView::Creds);
    insta::assert_snapshot!("tree__map__creds", checked(&app));
}

#[test]
fn tree_map_empty() {
    let mut app = App::sized(120, 40);
    app.lens();
    app.act(LensView::Surface.action());
    app.settle();
    insta::assert_snapshot!("tree__map__empty", checked(&app));
}

/// A modal (Add rule) is a `MODAL` dialog holding the focus: the chain is
/// the modal's (`text_input` → `target`).
#[test]
fn tree_map_modal() {
    let mut app = app_on(LensView::Scope);
    app.act(Action::Target(crate::action::TargetCmd::RuleAddInclude));
    app.settle();
    let tree = checked(&app);
    assert!(tree.contains("Dialog"), "{tree}");
    all_nodes("modal", &app);
}

/// The URL table open (L6): the header row lists the sortable columns,
/// each carrying its sort as `Primary`; the sorted column is `SELECTED`
/// (roles-tables, tree-only port — the drawn header is unchanged).
#[test]
fn tree_map_urls() {
    let (t, _api) = super::tests::l6::table();
    let mut app = App::sized(120, 40);
    app.install(Box::new(t));
    app.act(Action::SelectTab(TabId(4)));
    assert_eq!(app.active(), ToolId::Target);
    app.settle();
    let tree = checked(&app);
    assert!(tree.contains("ColumnHeader \"St\""), "{tree}");
    assert!(tree.contains("ColumnHeader \"Path\""), "{tree}");
    assert!(tree.contains("target.urls.sort_by.path"), "{tree}");
    // The default sort (path) marks its column selected.
    assert!(tree.contains("ColumnHeader \"Path\" [selected]"), "{tree}");
    insta::assert_snapshot!("tree__map__urls", tree);
}
