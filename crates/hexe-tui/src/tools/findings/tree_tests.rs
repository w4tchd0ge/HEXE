//! ST5: Findings' semantic tree (`tree.rs`, `docs/ux/findings.md` "Tree
//! schema"): tree snapshots per scenario (`tree__findings__<scenario>`,
//! beside the cell snapshots), the resolve table, agent exposure, untrusted
//! text, the dispatcher reading the lens from its tree, and the layout map
//! the renderer fills.

use super::*;
use crate::hit::HitTarget;
use crate::tree::{snapshot, Tree, TreeBuilder};
use hexe_core::tree::{AgentExposure, NodeState, Origin, Role};

fn built(f: &Findings) -> (super::super::tree::FindingsTree, Tree) {
    let b = super::super::tree::build(f, true);
    let t = TreeBuilder::new().build(b.spec.clone());
    (b, t)
}

/// Pins `f`'s tree as `tree__findings__<scenario>` and checks the
/// invariants every scenario keeps.
fn assert_tree(scenario: &str, f: &Findings) {
    let (b, t) = built(f);
    invariants(&b, &t);
    dispatches_as_before(f);
    insta::assert_snapshot!(format!("tree__findings__{scenario}"), snapshot(&t));
}

/// The dispatcher reads Findings from its tree and nothing changes for the
/// user: the chain from the focus path is the chain Findings' state says,
/// and every chord bound along it dispatches what the keymap says.
fn dispatches_as_before(f: &Findings) {
    let lens = f.tree();
    let view = crate::dispatch::View::ported(lens);
    let chain = view.chain();
    assert_eq!(chain, f.focus_chain(), "chain from the focus path");
    let km = match Keymap::defaults() {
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
fn invariants(b: &super::super::tree::FindingsTree, t: &Tree) {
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
                                | Action::MessageView { .. }
                                | Action::Findings(
                                    FindingsCmd::SortBy(_)
                                        | FindingsCmd::FilterSeverity(_)
                                        | FindingsCmd::FilterStatus(_)
                                        | FindingsCmd::ClearFilters
                                        | FindingsCmd::Open(_)
                                        | FindingsCmd::ListDuplicates
                                        | FindingsCmd::ViewNext
                                        | FindingsCmd::ViewPrev
                                )
                        )
                    ) || crate::ui::roles::message::find::agent_readable(a.name.as_str()),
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
    assert_tree("empty", &Findings::default());
}

#[test]
fn tree_list() {
    let f = sample_loaded();
    assert_tree("list", &f);
    let (_, t) = built(&f);
    // Rows are keyed by the finding, their titles are a target's text.
    let Some(first) = f.rows.first() else {
        panic!("no rows")
    };
    let row = node_at(&t, &format!("root/findings/list/rows/finding:{}", first.id));
    assert_eq!(row.role, Role::Row);
    assert_eq!(row.value.as_ref().map(|v| &v.origin), Some(&Origin::Target));
    let rows = node_at(&t, "root/findings/list/rows");
    assert!(rows.state.contains(NodeState::FOCUSED));
}

/// Every verb the evidence viewer's node offers is one Findings takes.
#[test]
fn the_evidence_viewers_verbs_are_handled() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.panes.set_focus(DETAIL);
    f.select_detail(Row::Evidence(0));
    act(&mut f, &fake, Action::Confirm);
    serve(&mut f, &fake, &mut w);
    f.panes.set_focus(VIEWER);
    crate::ui::roles::message::tests::verbs_are_handled(&mut f);
}

#[test]
fn tree_detail_evidence() {
    let s = evidence_state(false);
    let Some(f) = s
        .tools
        .get(ToolId::Findings.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Findings>())
    else {
        panic!("no findings")
    };
    assert_tree("detail-evidence", f);
}

#[test]
fn tree_filter_editing() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Search);
    assert!(matches!(f.input, Some(Input::Filter(_))));
    assert_tree("filter-editing", &f);
}

#[test]
fn tree_field_editing() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.panes.set_focus(DETAIL);
    f.select_detail(Row::Title);
    act(&mut f, &fake, Action::Confirm);
    assert!(matches!(f.input, Some(Input::Field(Row::Title, _))));
    assert_tree("field-editing", &f);
}

#[test]
fn tree_cvss_open() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.panes.set_focus(DETAIL);
    f.select_detail(Row::Cvss);
    act(&mut f, &fake, Action::Confirm);
    assert!(f.cvss_open);
    assert_tree("cvss-open", &f);
}

#[test]
fn tree_duplicate() {
    let (_, _, f) = with_duplicate(3);
    assert_tree("duplicate", &f);
    let (b, t) = built(&f);
    let link = node_at(
        &t,
        &format!("root/findings/detail/rows/finding:{}/open", id(2)),
    );
    assert_eq!(
        b.resolve(link.id, "mouse.findings_open"),
        Some(&Action::Findings(FindingsCmd::Open(2)))
    );
}

#[test]
fn tree_export_dialog() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    assert!(f.transfer.is_some());
    assert_tree("export", &f);
    let (_, t) = built(&f);
    let d = node_at(&t, "root/findings/transfer");
    assert!(d.state.contains(NodeState::MODAL));
}

#[test]
fn tree_import_dialog() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Import));
    assert_tree("import", &f);
}

/// Ids are key paths: re-sorting or scrolling the list leaves a finding's
/// row id where it was.
#[test]
fn row_ids_survive_a_resort() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    let Some(first) = f.rows.first().map(|r| r.id) else {
        panic!("no rows")
    };
    let (_, before) = built(&f);
    act(&mut f, &fake, Action::Findings(FindingsCmd::ToggleSortDir));
    serve(&mut f, &fake, &mut w);
    let (_, after) = built(&f);
    let path = format!("root/findings/list/rows/finding:{first}");
    assert_eq!(node_at(&before, &path).id, node_at(&after, &path).id);
}

/// Every click region Findings draws is a node of its tree (rule 10): no
/// bare button, row or pane region of the lens is left in the hit map, and
/// a node's press is what the old region did.
#[test]
fn every_click_region_is_a_node() {
    for (name, state) in [
        ("list", state_with(sample_loaded())),
        ("evidence", evidence_state(true)),
        ("duplicate", state_with(with_duplicate(3).2)),
        ("export", {
            let mut w = World::sample();
            let fake = Fake::default();
            let mut f = loaded(&mut w, &fake);
            act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
            state_with(f)
        }),
    ] {
        let app = App::with_state(state, 160, 45);
        let hits = app.hits();
        let tab = ToolId::Findings.tab();
        for (r, t) in hits.regions() {
            // The status bar's hints (the last row) are the shell's.
            if r.y + 1 >= 45 {
                continue;
            }
            let bare = match t {
                HitTarget::Button(a) | HitTarget::ReleaseButton(a) => matches!(
                    **a,
                    Action::Findings(
                        FindingsCmd::SortBy(_)
                            | FindingsCmd::FilterSeverity(_)
                            | FindingsCmd::FilterStatus(_)
                            | FindingsCmd::ClearFilters
                            | FindingsCmd::SetStatus(_)
                            | FindingsCmd::SetSeverity(_)
                            | FindingsCmd::CvssSet { .. }
                            | FindingsCmd::Open(_)
                            | FindingsCmd::MergeInto(_)
                            | FindingsCmd::DismissDuplicate(_)
                            | FindingsCmd::ListDuplicates
                            | FindingsCmd::ViewNext
                            | FindingsCmd::ViewPrev
                            | FindingsCmd::TransferPick { .. }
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
        let placed = hits.layout().len();
        assert!(placed > 10, "{name}: {placed} nodes placed");
    }
}

/// A click on a column header still sorts, through its node.
#[test]
fn a_header_click_sorts_through_its_node() {
    let mut app = App::with_state(state_with(sample_loaded()), 160, 45);
    let id = super::super::tree::Ids::header(FindingColumn::Title);
    let Some((rect, _, _)) = app
        .hits()
        .layout()
        .iter()
        .find(|(_, n, _)| *n == id)
        .copied()
    else {
        panic!("header not placed")
    };
    assert_eq!(
        app.hits().hit(rect.x, rect.y),
        Some(&HitTarget::Button(Box::new(Action::Findings(
            FindingsCmd::SortBy(FindingColumn::Title)
        ))))
    );
    app.click(rect.x, rect.y);
    let f = app
        .state
        .tools
        .get(ToolId::Findings.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Findings>());
    assert_eq!(f.map(|f| f.sort), Some(FindingColumn::Title));
}
