//! UA2 (MENU-01, MAP-02, MENU-02, MAP-05): under the lens shell a pivot to
//! a host or service selects its Map row (never a silent Graph view), `→
//! run a tool on …` opens that row's Run ▸, and a path with requests offers
//! Send to Recast / Ritual in its menu, Space menu and footer.

use hexe_core::graph::{NodeId, PivotAction};

use super::super::super::SURF_TREE;
use super::*;
use crate::tools::{AppRequest, ToolCx, ToolView};

fn show(t: &mut Target, node: NodeId) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    assert!(t.receive(&AppRequest::ShowGraphNode(Box::new(node)), &mut cx));
    cx.take_requests()
}

#[test]
fn a_service_pivot_selects_the_service_row() {
    let mut t = mock_target();
    select(&mut t, "shop.acme.test");
    show(
        &mut t,
        NodeId::Service {
            host: "shop.acme.test".to_owned(),
            port: 8080,
        },
    );
    assert_eq!(
        t.surface.selected_row().map(|r| r.label.as_str()),
        Some("8080 http")
    );
    assert_eq!(t.surface_panes.focus(), SURF_TREE);
    assert!(
        t.surface_on(),
        "still the Map's surface, not the Graph view"
    );
}

#[test]
fn a_service_under_a_collapsed_host_is_opened_and_selected() {
    let mut t = mock_target();
    t.command_for_test(TargetCmd::CollapseAll);
    assert!(!labels(&t).iter().any(|l| l.contains("8080 http")));
    show(
        &mut t,
        NodeId::Service {
            host: "shop.acme.test".to_owned(),
            port: 8080,
        },
    );
    assert_eq!(
        t.surface.selected_row().map(|r| r.label.as_str()),
        Some("8080 http"),
        "{:?}",
        labels(&t)
    );
}

#[test]
fn a_host_not_on_the_map_says_so() {
    let mut t = mock_target();
    let reqs = show(&mut t, NodeId::Host("nowhere.test".to_owned()));
    assert!(
        reqs.iter().any(|r| matches!(r,
            AppRequest::Toast(text, _) if text.contains("is not on the Map"))),
        "{reqs:?}"
    );
}

#[test]
fn run_waits_for_a_pending_node() {
    let mut t = mock_target();
    t.pending_node = Some(super::super::super::surface_ops::PendingNode::new(
        NodeId::Host("shop.acme.test".to_owned()),
    ));
    assert!(t.run_when_placed());
    t.pending_node = None;
    assert!(!t.run_when_placed());
}

#[test]
fn a_path_with_requests_offers_its_sends() {
    let mut t = mock_target();
    select(&mut t, "cart");
    let m = t.surface_menu().expect("a menu");
    let acts = m.actions();
    assert!(acts.contains(&Action::SendToRecast), "{acts:?}");
    assert!(acts.contains(&Action::SendToRitual), "{acts:?}");
    // No card loaded (under 100 cells): the newest request goes through
    // the pivot path.
    let mut cx = ToolCx::default();
    assert!(t.surface_row_action(&Action::SendToRecast, &mut cx));
    let reqs = cx.take_requests();
    assert!(
        reqs.iter().any(|r| matches!(r, AppRequest::Run(a)
            if **a == Action::Pivot(Box::new(PivotAction::SendToRecast(HistoryId(8)))))),
        "{reqs:?}"
    );
    // The footer leads with the pivots.
    let verbs: Vec<&str> = t.surface_hints().iter().map(|h| h.verb).collect();
    assert_eq!(
        &verbs[..4],
        &["open", "recast", "traffic", "pivot"],
        "{verbs:?}"
    );
    // The Space menu's Act rows lead with them.
    let act: Vec<&str> = t.surface_act_rows().iter().map(|(_, n)| *n).collect();
    assert_eq!(&act[..2], &["recast", "ritual"]);
    // A host row has no sends.
    select(&mut t, "shop.acme.test");
    let acts = t.surface_menu().expect("a menu").actions();
    assert!(!acts.contains(&Action::SendToRecast), "{acts:?}");
    assert!(!t
        .surface_act_rows()
        .iter()
        .any(|(a, _)| *a == Action::SendToRecast));
}

/// MENU-01/MAP-02: `→ run a tool on …` (the pivot, then Run ▸) lands on the
/// row and opens its menu, as `r` does; never silent.
#[test]
fn run_a_tool_opens_the_rows_run_menu() {
    let mut t = mock_target();
    select(&mut t, "shop.acme.test");
    show(
        &mut t,
        NodeId::Service {
            host: "shop.acme.test".to_owned(),
            port: 443,
        },
    );
    assert!(t.just_placed);
    let mut cx = ToolCx::default();
    t.command(TargetCmd::RunAction, None, &mut cx);
    assert!(!t.just_placed);
    let reqs = cx.take_requests();
    assert!(
        reqs.iter().any(|r| matches!(r, AppRequest::OpenOverlay(_))),
        "{reqs:?}"
    );
}

/// UA2 review: `→ run a tool on …` for a host the Map does not show says
/// so and never opens Run ▸ on the row that happens to be selected (it
/// would offer tools against another service).
#[test]
fn a_missed_pivot_never_runs_on_the_selected_row() {
    let mut t = mock_target();
    select(&mut t, "shop.acme.test");
    show(
        &mut t,
        NodeId::Service {
            host: "shop.acme.test".to_owned(),
            port: 443,
        },
    );
    let reqs = show(&mut t, NodeId::Host("nowhere.test".to_owned()));
    assert!(
        reqs.iter().any(|r| matches!(r,
            AppRequest::Toast(text, _) if text.contains("is not on the Map"))),
        "{reqs:?}"
    );
    let mut cx = ToolCx::default();
    t.command(TargetCmd::RunAction, None, &mut cx);
    let reqs = cx.take_requests();
    assert!(
        !reqs.iter().any(|r| matches!(r, AppRequest::OpenOverlay(_))),
        "Run ▸ opened on another row: {reqs:?}"
    );
    // The user's own `r` afterwards runs as ever.
    let mut cx = ToolCx::default();
    t.command(TargetCmd::RunAction, None, &mut cx);
    assert!(cx
        .take_requests()
        .iter()
        .any(|r| matches!(r, AppRequest::OpenOverlay(_))));
}

/// UA2 UX: a path's finding rows say what they need instead of `no
/// request selected` (they record the request its card previews).
#[test]
fn a_path_without_its_card_says_to_open_it_for_a_finding() {
    let mut t = mock_target();
    select(&mut t, "cart");
    assert_eq!(
        t.path_finding_source().map(|r| r.err()),
        Some(Some("open its card first"))
    );
    select(&mut t, "shop.acme.test");
    assert!(t.path_finding_source().is_none());
}
