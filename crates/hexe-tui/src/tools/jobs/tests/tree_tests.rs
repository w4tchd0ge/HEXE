//! ST5: the Jobs lens's Tools view as a semantic tree (`tree.rs`,
//! `docs/ux/jobs.md` "Tree schema: the Tools view"): tree snapshots per
//! scenario (`tree__jobs__<scenario>`), the resolve table, agent exposure,
//! untrusted text, the dispatcher reading the view from its tree, and the
//! layout map the renderer fills.

use super::*;
use crate::tree::{snapshot, Tree, TreeBuilder};
use hexe_core::tree::{AgentExposure, NodeState, Origin, Role};

fn jobs_of(app: &App) -> &Jobs {
    match app
        .state
        .tools
        .get(ToolId::Tools.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Jobs>())
    {
        Some(j) => j,
        None => panic!("no Jobs tool"),
    }
}

fn built(j: &Jobs) -> (super::super::tree::JobsTree, Tree) {
    let b = super::super::tree::build(j, true);
    let t = TreeBuilder::new().build(b.spec.clone());
    (b, t)
}

/// Pins `j`'s tree as `tree__jobs__<scenario>` and checks the invariants
/// every scenario keeps.
fn assert_tree(scenario: &str, j: &Jobs) {
    let (b, t) = built(j);
    invariants(&b, &t);
    dispatches_as_before(j);
    insta::assert_snapshot!(format!("tree__jobs__{scenario}"), snapshot(&t));
}

/// The dispatcher reads the view from its tree and nothing changes: the
/// chain from the focus path is the view's own, and every chord bound
/// along it dispatches what the keymap says.
fn dispatches_as_before(j: &Jobs) {
    let lens = j.tree();
    let view = crate::dispatch::View::ported(lens);
    let chain = view.chain();
    assert_eq!(chain, j.focus_chain(), "chain from the focus path");
    let km = match crate::keymap::Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let mut seen = 0;
    for c in chain
        .iter()
        .copied()
        .chain([crate::keymap::Context::Global])
    {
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
}

/// No build problem; every node action resolves; agents get only what
/// moves the view; HEXE labels only.
fn invariants(b: &super::super::tree::JobsTree, t: &Tree) {
    assert_eq!(t.problems(), [], "build problems");
    for n in t.nodes() {
        assert_eq!(n.label.origin, Origin::Hexe, "label of {:?}", n.key);
        for a in &n.actions {
            let act = b.resolve(n.id, a.name.as_str());
            assert!(act.is_some(), "{} on {:?} does not resolve", a.name, n.key);
            if a.agent != AgentExposure::Never {
                assert!(
                    matches!(
                        act,
                        Some(
                            Action::Search
                                | Action::Jobs(
                                    JobsCmd::Output
                                        | JobsCmd::Results
                                        | JobsCmd::FindNext
                                        | JobsCmd::FindPrev
                                        | JobsCmd::FindClose
                                        // JB: these move the view only.
                                        | JobsCmd::HostNext
                                        | JobsCmd::HostPrev
                                        | JobsCmd::NextRunning
                                        | JobsCmd::GoJob(_)
                                        | JobsCmd::GoScan(_)
                                        | JobsCmd::GoResult(..)
                                )
                        )
                    ),
                    "{} is agent-exposed",
                    a.name
                );
            }
        }
    }
}

fn node_at<'t>(t: &'t Tree, path: &str) -> &'t crate::tree::Node {
    let keys = match hexe_core::tree::decode_path(path) {
        Ok(k) => k,
        Err(e) => panic!("{path}: {e}"),
    };
    match t.by_path(&keys) {
        Some(n) => n,
        None => panic!("no node at {path}\n{}", snapshot(t)),
    }
}

#[test]
fn tree_empty() {
    assert_tree("empty", &Jobs::default());
}

#[test]
fn tree_jobs_and_output() {
    let app = panel(120, 40);
    let j = jobs_of(&app);
    assert_tree("output", j);
    let (_, t) = built(j);
    let r = node_at(&t, "root/jobs/tools/table/rows/job:1");
    assert_eq!(r.role, Role::ListItem);
    assert_eq!(r.value.as_ref().map(|v| &v.origin), Some(&Origin::Target));
    let cmd = node_at(&t, "root/jobs/tools/lower/command");
    assert_eq!(cmd.value.as_ref().map(|v| &v.origin), Some(&Origin::Target));
}

#[test]
fn tree_results() {
    let app = results_app(filed_row(7), 120, 40);
    assert_tree("results", jobs_of(&app));
}

#[test]
fn tree_find() {
    let mut app = panel(120, 40);
    app.act(Action::Search);
    app.type_text("nmap");
    let j = jobs_of(&app);
    assert!(j.find_editing());
    assert_tree("find", j);
    let (_, t) = built(j);
    let field = node_at(&t, "root/jobs/tools/lower/find/field");
    assert!(field.state.contains(NodeState::FOCUSED));
}

#[test]
fn tree_form() {
    let mut app = panel(120, 40);
    app.act(Action::Jobs(JobsCmd::New));
    let j = jobs_of(&app);
    assert!(j.form.is_some());
    assert_tree("form", j);
    let (_, t) = built(j);
    assert!(node_at(&t, "root/jobs/tools/form")
        .state
        .contains(NodeState::MODAL));
}

/// The subfinder form's `All sources` bool: it offers the shared toggle
/// name next to its own id, resolved to the action that flips it.
#[test]
fn tree_form_subfinder() {
    let mut app = panel(120, 40);
    app.act(Action::Jobs(JobsCmd::New));
    for i in 0..16u8 {
        app.act(Action::Jobs(JobsCmd::FormTool(i)));
        if jobs_of(&app)
            .form
            .as_ref()
            .is_some_and(|f| f.wants_all_sources())
        {
            break;
        }
    }
    let j = jobs_of(&app);
    assert!(
        j.form.as_ref().is_some_and(|f| f.wants_all_sources()),
        "subfinder picked"
    );
    let (b, t) = built(j);
    let sources = node_at(&t, "root/jobs/tools/form/sources");
    assert!(
        sources
            .actions
            .iter()
            .any(|a| a.name.as_str() == crate::ui::roles::field::TOGGLE),
        "the bool offers the shared toggle name"
    );
    assert_eq!(
        b.resolve(sources.id, crate::ui::roles::field::TOGGLE),
        Some(&Action::Jobs(JobsCmd::FormCheck))
    );
    assert_tree("form-subfinder", j);
}

/// Every click region the view draws is a node of its tree (rule 10):
/// no bare button, row or pane region of the view is left in the hit map.
#[test]
fn every_click_region_is_a_node() {
    let mut find = panel(160, 45);
    find.act(Action::Search);
    find.type_text("nmap");
    find.settle();
    let mut form = panel(160, 45);
    form.act(Action::Jobs(JobsCmd::New));
    form.settle();
    for (name, app) in [
        ("output", panel(160, 45)),
        ("results", results_app(filed_row(7), 160, 45)),
        ("find", find),
        ("form", form),
    ] {
        let hits = app.hits();
        let tab = ToolId::Tools.tab();
        for (r, t) in hits.regions() {
            // The status bar's hints (the last row) are the shell's.
            if r.y + 1 >= 45 {
                continue;
            }
            let bare = match t {
                HitTarget::Button(a) | HitTarget::ReleaseButton(a) => matches!(
                    **a,
                    Action::Jobs(
                        JobsCmd::New
                            | JobsCmd::Output
                            | JobsCmd::Results
                            | JobsCmd::ShowInServices
                            | JobsCmd::FindNext
                            | JobsCmd::FindPrev
                            | JobsCmd::FindClose
                            | JobsCmd::FormTool(_)
                            | JobsCmd::FormField(_)
                            | JobsCmd::FormCheck
                    ) | Action::Search
                ),
                // The table role keeps a row's press beside its node.
                HitTarget::Row { tool, .. } | HitTarget::Pane { tool, .. } => {
                    *tool == tab && !hits.layout().iter().any(|(at, _, _)| at == r)
                }
                _ => false,
            };
            assert!(!bare, "{name}: {t:?} at {r:?} is not a node");
        }
        assert!(hits.layout().len() > 3, "{name}: {:?}", hits.layout());
    }
}

/// A click on the Results tab still shows the results, through its node.
#[test]
fn the_results_tab_click_runs_through_its_node() {
    let mut app = panel(120, 40);
    open_output(&mut app);
    let id = super::super::tree::Ids::view("results");
    let Some((rect, _, _)) = app
        .hits()
        .layout()
        .iter()
        .find(|(_, n, _)| *n == id)
        .copied()
    else {
        panic!("tab not placed")
    };
    assert_eq!(
        app.hits().hit(rect.x, rect.y),
        Some(&HitTarget::Button(Box::new(Action::Jobs(JobsCmd::Results))))
    );
    app.click(rect.x, rect.y);
    assert_eq!(jobs_of(&app).lower, Lower::Results);
}
