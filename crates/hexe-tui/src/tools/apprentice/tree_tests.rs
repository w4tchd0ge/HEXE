//! ST5: the Apprentice lens's semantic tree (`tree.rs`, schema in
//! `docs/ux/apprentice.md` "Tree schema (ST5, as built)"): tree
//! snapshots, the chain from the focus path (the pane chain exactly), key
//! parity, every click region a node, and the confirm queue staying
//! fail-closed against agents (`ui_act` can never approve, deny, run or
//! import a card).

use hexe_core::tree::AgentExposure;

use super::tests::{busy_state, lens, lens_app, pending_state};
use super::ApprenticeLens;
use crate::a11y::allow::{self, Refusal};
use crate::action::Action;
use crate::apprentice::{ApprenticeCmd as Cmd, CardButton, LensTab};
use crate::hit::HitTarget;
use crate::keymap::{Context, Keymap};
use crate::testkit::App;
use crate::tools::{ToolId, ToolView};
use crate::tree::{snapshot, TreeBuilder};

/// The tree as the dispatcher reads it, checked like every ported lens.
fn checked(app: &App) -> String {
    let l: &ApprenticeLens = lens(app);
    let lens = l.tree();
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
    assert_eq!(chain, l.focus_chain(), "chain from the focus path");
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

/// Every click region the lens draws is a node with the press it had.
fn all_nodes(name: &str, app: &App) {
    let hits = app.hits();
    let tab = ToolId::Apprentice.tab();
    let (_, h) = app.size();
    for (r, t) in hits.regions() {
        // The shell's chrome: the stats bar, context line, status line.
        if r.y + 1 >= h || r.y < 2 {
            continue;
        }
        let bare = match t {
            HitTarget::Button(a) | HitTarget::ReleaseButton(a) => {
                matches!(
                    **a,
                    Action::Apprentice(Cmd::Press(..) | Cmd::FocusCard(_) | Cmd::ShowThreadAt(_))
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

fn view(app: &mut App, tab: LensTab) {
    app.act(Action::Apprentice(Cmd::View(tab)));
    app.settle();
}

#[test]
fn tree_inbox_with_a_pending_send() {
    let app = lens_app(120, 40, pending_state());
    insta::assert_snapshot!("tree__apprentice__inbox", checked(&app));
    all_nodes("inbox", &app);
    // The card's buttons are placed as their nodes (adopted from the
    // window's card component).
    let placed: Vec<_> = app.hits().layout().iter().map(|(_, id, _)| *id).collect();
    assert!(placed.contains(&super::tree::Ids::card()));
    let buttons = placed
        .iter()
        .filter(|id| {
            [CardButton::Approve, CardButton::Deny]
                .iter()
                .any(|b| super::tree::Ids::button(*b) == **id)
        })
        .count();
    assert!(buttons > 0, "no card button placed as its node");
}

#[test]
fn every_view_and_size() {
    for (w, h) in [(80, 24), (120, 40), (200, 60)] {
        let mut app = lens_app(w, h, busy_state());
        checked(&app);
        all_nodes("inbox", &app);
        for tab in [
            LensTab::Thread,
            LensTab::Activity,
            LensTab::Cage,
            LensTab::Memory,
        ] {
            view(&mut app, tab);
            checked(&app);
            all_nodes(&format!("{tab:?} at {w}x{h}"), &app);
        }
    }
    let mut app = lens_app(120, 40, busy_state());
    view(&mut app, LensTab::Activity);
    insta::assert_snapshot!("tree__apprentice__activity", checked(&app));
    view(&mut app, LensTab::Cage);
    insta::assert_snapshot!("tree__apprentice__cage", checked(&app));
}

#[test]
fn the_detail_focused_has_its_own_chain() {
    let mut app = lens_app(120, 40, pending_state());
    app.act(Action::FocusNext);
    app.settle();
    assert!(lens(&app).detail_focused());
    checked(&app);
    all_nodes("detail focused", &app);
}

/// The confirm queue stays fail-closed (QA brief, ST5): with a pending
/// send on screen, no node of the window offers agents a way to approve,
/// deny, run, import, accept or discard a card, and `ui_act`'s resolver
/// refuses every such action.
#[test]
fn no_card_button_is_agent_runnable() {
    let app = lens_app(120, 40, pending_state());
    let Some(view) = app.state.window_view() else {
        panic!("no window view")
    };
    let mut card_actions = 0;
    for n in view.tree().nodes() {
        for a in &n.actions {
            let Some(action) = view.resolve(n.id, a.name.as_str()) else {
                continue;
            };
            let decides = matches!(
                action,
                Action::Apprentice(
                    Cmd::Press(..) | Cmd::ApproveSend | Cmd::DenySend | Cmd::FocusCard(_)
                )
            );
            if !decides {
                continue;
            }
            card_actions += 1;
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
    assert!(card_actions >= 2, "the pending card's buttons are nodes");
    // The reviewed table refuses every card button on any card.
    for which in [
        CardButton::Approve,
        CardButton::Run,
        CardButton::Deny,
        CardButton::Import,
        CardButton::Copy,
    ] {
        assert!(!allow::agent_may_run(&Action::Apprentice(Cmd::Press(
            5, which
        ))));
    }
    assert!(!allow::agent_may_run(&Action::Apprentice(Cmd::ApproveSend)));
    assert!(!allow::agent_may_run(&Action::Apprentice(Cmd::DenySend)));
}
