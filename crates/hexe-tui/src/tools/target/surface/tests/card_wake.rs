//! QA-2260: the Map card, its request preview and a drilled-in card are
//! painted as soon as their off-thread reads land, with no further input.
//!
//! These drive the whole app over a real engine (the example project): the
//! notices come through the real channel and nothing else happens between
//! them — no key, no click, no tick — exactly what the event loop does when
//! the user moves the selection and then waits.

use std::time::Duration;

use hexe_core::graph::NodeId;

use super::super::super::card::{Act, Line};
use super::super::super::{Target, SURF_CARD};
use crate::action::{Action, TargetCmd};
use crate::app;
use crate::testkit::{App, RealEngine};
use crate::tools::ToolId;
use crate::tutorial::headless_tests::{fixture_with, settle};

/// How long a card read may take on a loaded debug build.
const BOUND: Duration = Duration::from_secs(10);

fn target(a: &App) -> &Target {
    a.state.tools[ToolId::Target.index()]
        .as_any()
        .and_then(|t| t.downcast_ref::<Target>())
        .expect("the Target tool")
}

fn target_mut(a: &mut App) -> &mut Target {
    a.state.tools[ToolId::Target.index()]
        .as_any_mut()
        .and_then(|t| t.downcast_mut::<Target>())
        .expect("the Target tool")
}

/// The card and its preview stand on the selected node with nothing in
/// flight.
fn painted(a: &App) -> bool {
    let c = &target(a).card;
    let card_ok = c.current() && !c.loading();
    let preview_ok = match c.subject() {
        Some(id) => c.loaded_for(id).is_some() && c.load.is_none(),
        None => true,
    };
    card_ok && preview_ok
}

/// Applies notices as they come (drawing after each batch, as the loop
/// does) and nothing else, until `done` holds; panics after [`BOUND`].
async fn only_notices(a: &mut App, rig: &mut RealEngine, done: impl Fn(&App) -> bool) {
    let deadline = tokio::time::Instant::now() + BOUND;
    while !done(a) {
        match tokio::time::timeout_at(deadline, rig.rx.recv()).await {
            Ok(Some(n)) => {
                rig.seen.push(n.clone());
                app::apply_notices(&mut a.state, n, &mut rig.rx);
                a.settle();
            }
            Ok(None) => panic!("the notice channel closed"),
            Err(_) => panic!(
                "not painted without input within {BOUND:?}:\n{}",
                a.screen()
            ),
        }
    }
}

/// The example project's Map, every row open, the card standing.
async fn map(w: u16, h: u16) -> (App, RealEngine) {
    let (mut a, mut rig) = fixture_with(w, h, None).await;
    // No first-visit tour over the card (it would take `Enter`).
    for t in crate::tutorial::model::tours() {
        a.state.tutorial.progress.tour_seen(&t.id);
    }
    a.act(Action::GoLens(crate::shell::lens::Lens::Map));
    settle(&mut a, &mut rig).await;
    a.act(Action::Target(TargetCmd::ExpandAll));
    settle(&mut a, &mut rig).await;
    only_notices(&mut a, &mut rig, painted).await;
    (a, rig)
}

/// A selection move paints the new node's card **and** its request
/// preview with no further input (before: the preview waited for the next
/// key, `Loading #N…` under the new context line).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_moved_selection_paints_card_and_preview_without_input() {
    let (mut a, mut rig) = map(160, 45).await;
    let mut moves = 0;
    for _ in 0..12 {
        let before = target(&a).card.standing().cloned();
        a.keys("down");
        if target(&a).card.standing().cloned() == before {
            continue;
        }
        moves += 1;
        only_notices(&mut a, &mut rig, painted).await;
        let screen = a.screen();
        assert!(
            !screen.contains("Loading"),
            "still loading after the reads landed:\n{screen}"
        );
    }
    assert!(moves >= 3, "the selection never moved");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A drilled-in card (a param, not a tree row) and its preview paint with
/// no further input.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_drilled_in_card_paints_without_input() {
    let (mut a, mut rig) = map(160, 45).await;
    // Down until a card offers a drill into a node that is not a tree row.
    let mut found = None;
    for _ in 0..20 {
        let lines: Vec<Line> = target(&a)
            .card
            .shown
            .as_ref()
            .map(|s| s.lines.clone())
            .unwrap_or_default();
        found = lines.iter().position(|l| {
            matches!(
                l.act().and_then(|a| match a {
                    Act::Drill { node, .. } => node.to_node(),
                    _ => None,
                }),
                Some(NodeId::ParamName(_) | NodeId::Cookie(_) | NodeId::ParamValue { .. })
            )
        });
        if found.is_some() {
            break;
        }
        a.keys("down");
        only_notices(&mut a, &mut rig, painted).await;
    }
    let Some(i) = found else {
        panic!("no param/cookie drill on any card:\n{}", a.screen());
    };
    {
        let t = target_mut(&mut a);
        t.surface_panes.set_focus(SURF_CARD);
        assert!(t.card.select(i));
    }
    a.state.dirty = true;
    a.settle();
    a.keys("enter");
    assert!(
        !target(&a).card.trail.is_empty(),
        "Enter did not drill:\n{}",
        a.screen()
    );
    only_notices(&mut a, &mut rig, painted).await;
    rig.shutdown(Duration::from_secs(3)).await;
}
