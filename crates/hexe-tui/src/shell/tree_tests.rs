//! ST3 part 2: the shell's navigation in the window tree (`tree.rs`,
//! `docs/ux/shell.md` "Tree schema"): tree snapshots per scenario
//! (`tree__shell__<scenario>`), every chrome click is a node action, the
//! shell nodes leave focus, chain and keys alone, and agents see only
//! navigation.

use hexe_core::tree::{AgentExposure, NodeKey, NodeState};

use super::*;
use crate::action::Action;
use crate::dispatch::View;
use crate::hit::HitTarget;
use crate::testkit::App;
use crate::tree::snapshot;

fn window(app: &App) -> View {
    match app.state.window_view() {
        Some(v) => v,
        None => panic!("no window view"),
    }
}

/// Traffic at `w`×40 (the rail is drawn from 150 columns).
fn traffic(w: u16) -> App {
    let mut app = App::sized(w, 40);
    app.lens();
    app.settle();
    app
}

/// Recast with one blank tab at `w`×40.
fn recast(w: u16) -> App {
    let mut app = traffic(w);
    app.act(Action::SwitchToRecast);
    app.act(Action::RecastNewTab);
    app.settle();
    app
}

/// The node at `path` (slots under the root).
fn node<'v>(v: &'v View, path: &[&'static str]) -> &'v crate::tree::Node {
    let mut keys = vec![crate::dispatch::root_key()];
    keys.extend(path.iter().map(|s| NodeKey::slot(s)));
    match v.tree().by_path(&keys) {
        Some(n) => n,
        None => panic!("no node at {path:?}"),
    }
}

#[test]
fn tree_snapshots_per_scenario() {
    let app = traffic(120);
    insta::assert_snapshot!("tree__shell__traffic", snapshot(window(&app).tree()));
    let app = recast(160);
    insta::assert_snapshot!("tree__shell__recast-wide", snapshot(window(&app).tree()));
    let mut app = traffic(120);
    app.act(Action::Shell(ShellCmd::GoMenu));
    insta::assert_snapshot!("tree__shell__go-menu", snapshot(window(&app).tree()));
    let mut app = traffic(120);
    app.act(Action::Shell(ShellCmd::SpaceMenu));
    insta::assert_snapshot!("tree__shell__space-menu", snapshot(window(&app).tree()));
    let own = |app: &App, key: &str| {
        let tree = snapshot(window(app).tree());
        let depth = |l: &str| l.len() - l.trim_start().len();
        let mut lines = tree.lines().skip_while(|l| !l.ends_with(key));
        let first = lines.next().unwrap_or_default();
        let below = lines.take_while(|l| depth(l) > depth(first));
        std::iter::once(first)
            .chain(below)
            .fold(String::new(), |s, l| s + l + "\n")
    };
    let app = waiting();
    insta::assert_snapshot!("tree__shell__waiting", own(&app, "#waiting"));
    let app = messages();
    insta::assert_snapshot!("tree__shell__messages", own(&app, "#messages-panel"));
}

/// Traffic with the waiting line (`docs/ux/no-dashboard.md`).
fn waiting() -> App {
    let mut app = traffic(120);
    app.state.waiting.counts = crate::shell::waiting::sample();
    app
}

/// Traffic with the Messages panel open on one error.
fn messages() -> App {
    let mut app = traffic(120);
    app.state.toast(
        "Cannot save the project: disk full",
        crate::toast::ToastLevel::Error,
    );
    app.act(Action::Messages(crate::messages::MessagesCmd::Show));
    app
}

#[test]
fn the_tree_builds_without_problems() {
    for app in [traffic(120), recast(160), waiting(), messages()] {
        let v = window(&app);
        assert!(v.tree().problems().is_empty(), "{:?}", v.tree().problems());
    }
}

/// Rule 11: every click the stats bar, the rail and the status line offer
/// runs an action some node of the window tree offers and resolves to.
#[test]
fn every_chrome_click_is_a_node_action() {
    for app in [traffic(160), recast(160), traffic(120)] {
        let v = window(&app);
        let offered: Vec<Action> = v
            .tree()
            .preorder()
            .flat_map(|n| {
                n.actions
                    .iter()
                    .filter_map(|a| v.resolve(n.id, a.name.as_str()).cloned())
                    .collect::<Vec<_>>()
            })
            .collect();
        let (w, h) = app.size();
        let rail = if app.state.rail_shown() {
            app.state.rail_cols(app.size().0)
        } else {
            0
        };
        let mut checked = 0;
        for (rect, target) in app.hits().regions() {
            let chrome =
                rect.y < app.state.context_row() || rect.y + 1 == h || rect.x + rect.width <= rail;
            let HitTarget::Button(action) = target else {
                continue;
            };
            if !chrome || rect.width == w && rect.height > 1 {
                continue;
            }
            checked += 1;
            assert!(
                offered.contains(action),
                "{action:?} at {rect:?} is not a node action"
            );
        }
        assert!(checked >= 3, "found the chrome's buttons ({checked})");
    }
}

#[test]
fn shell_nodes_leave_focus_chain_and_keys_alone() {
    for app in [traffic(120), recast(160)] {
        let lean = match app.state.ui_view() {
            Some(v) => v,
            None => panic!("no view"),
        };
        let full = window(&app);
        assert_eq!(lean.focus_path(), full.focus_path());
        assert_eq!(lean.chain(), full.chain());
        assert_eq!(lean.node_groups(), full.node_groups());
        for action in Action::all() {
            assert_eq!(lean.key(action.clone()), full.key(action));
        }
        assert!(full
            .tree()
            .preorder()
            .filter(|n| n.depth == 1)
            .skip(1)
            .all(|n| !n.state.contains(NodeState::FOCUSED) && !n.state.contains(NodeState::MODAL)));
    }
}

#[test]
fn shell_actions_resolve_through_the_dispatcher() {
    let mut app = recast(160);
    // Recast's tab list is its page on the rail (F9); `← Places` puts the
    // places back.
    app.act(Action::RecastList(
        crate::tools::recast::list_actions::ListCmd::Places,
    ));
    app.settle();
    let v = window(&app);
    let traffic = node(&v, &["rail", "lenses", "traffic"]);
    assert_eq!(
        v.resolve(traffic.id, "lens.traffic"),
        Some(&crate::shell::lens::Lens::Traffic.go_action())
    );
    let place = node(&v, &["places", "recast"]);
    assert!(place.state.contains(NodeState::SELECTED));
    assert_eq!(
        v.resolve(place.id, Action::SwitchToRecast.id()),
        Some(&Action::SwitchToRecast)
    );
    let go = node(&v, &["go-menu"]);
    assert!(go.state.contains(NodeState::COLLAPSED));
    assert_eq!(
        v.resolve(go.id, "shell.go_menu"),
        Some(&Action::Shell(ShellCmd::GoMenu))
    );
    let intercept = node(&v, &["stats", "intercept"]);
    assert_eq!(
        v.resolve(intercept.id, Action::ToggleIntercept.id()),
        Some(&Action::ToggleIntercept)
    );
    // A node offers only its own actions.
    assert_eq!(v.resolve(intercept.id, "lens.traffic"), None);
}

/// §12: navigation is `Read`; intercept, casting, sending and anything
/// else is `Never` (nothing that sends traffic or changes scope).
#[test]
fn agents_see_navigation_only() {
    let mut app = recast(160);
    app.act(Action::Shell(ShellCmd::SpaceMenu));
    let v = window(&app);
    let mut read = 0;
    for n in v.tree().preorder().filter(|n| n.depth > 0) {
        for a in &n.actions {
            let Some(action) = v.resolve(n.id, a.name.as_str()) else {
                continue;
            };
            assert_ne!(a.agent, AgentExposure::Act, "{action:?}");
            if a.agent == AgentExposure::Read {
                read += 1;
                assert!(
                    !matches!(
                        action,
                        Action::ToggleIntercept | Action::CastRequest | Action::Quit
                    ),
                    "{action:?} is exposed"
                );
            }
        }
    }
    assert!(read > 10, "the lens and place tabs are readable ({read})");
    assert_eq!(exposure(&Action::ToggleIntercept), AgentExposure::Never);
    assert_eq!(exposure(&Action::CastRequest), AgentExposure::Never);
    assert_eq!(
        exposure(&crate::shell::lens::Lens::Map.go_action()),
        AgentExposure::Read
    );
}

/// ST5: how a view shows what it holds is readable (a sort, a message
/// view switch, the peek); forwarding, dropping, a filter or a highlight
/// is not.
#[test]
fn view_switches_are_read_and_changes_are_never() {
    use crate::action::{InterceptCmd, ViewCmd};
    use crate::tools::proxy::actions::{HistoryAction, HistoryColumn};
    for a in [
        Action::History(HistoryAction::SortBy(HistoryColumn::Url)),
        Action::Intercept(InterceptCmd::PaneView {
            response: true,
            view: ViewCmd::Hex,
        }),
        Action::View(ViewCmd::Brief),
        Action::View(ViewCmd::Peek),
        Action::ResponseDecoded(true),
    ] {
        assert_eq!(exposure(&a), AgentExposure::Read, "{a:?}");
    }
    for a in [
        Action::History(HistoryAction::HighlightNext),
        Action::History(HistoryAction::Comment),
        Action::Intercept(InterceptCmd::ForwardAll),
        Action::Render(crate::render_view::RenderCmd::ShowRender),
    ] {
        assert_eq!(exposure(&a), AgentExposure::Never, "{a:?}");
    }
}

#[test]
fn an_open_quick_menu_is_expanded() {
    let mut app = traffic(120);
    app.act(Action::Shell(ShellCmd::GoMenu));
    let v = window(&app);
    let go = node(&v, &["go-menu"]);
    assert!(go.state.contains(NodeState::EXPANDED));
    assert!(v.tree().children(go).len() > 5);
    let traffic = node(&v, &["go-menu", "lens.traffic"]);
    assert_eq!(
        v.resolve(traffic.id, "lens.traffic"),
        Some(&crate::shell::lens::Lens::Traffic.go_action())
    );
}

#[test]
fn the_rail_hides_when_it_is_not_drawn() {
    // Every page shows from 100 columns: a view's own, and the places.
    assert!(!node(&window(&traffic(120)), &["rail"])
        .state
        .contains(NodeState::HIDDEN));
    let places = |w: u16| {
        let mut app = traffic(w);
        app.act(Action::History(crate::action::HistoryAction::Places))
            .settle();
        window(&app)
    };
    let narrow = places(99);
    assert!(node(&narrow, &["rail"]).state.contains(NodeState::HIDDEN));
    let wide = places(100);
    assert!(!node(&wide, &["rail"]).state.contains(NodeState::HIDDEN));
    assert!(node(&wide, &["rail", "lenses", "traffic"])
        .state
        .contains(NodeState::SELECTED));
}

/// §7: over Recast the help overlay's Here groups and the palette's
/// leading rows are the focus path's nodes, deepest first; over an
/// unported view (Traffic) they stay grouped by context.
#[test]
fn help_and_palette_group_recast_by_node() {
    let app = recast(120);
    let groups = crate::help::groups(&app.state.help_source());
    let here: Vec<&str> = groups
        .iter()
        .filter(|g| g.section == crate::help::Section::Here)
        .map(|g| g.title.as_str())
        .collect();
    // The view's own keys lead (J1 UX review #2), then the split's (E3:
    // its turn; the layout actions are chordless, palette only), then the
    // editor's node.
    assert_eq!(
        here.get(..3),
        Some(&["Recast", "Recast · Request | Response", "Recast · Request"][..]),
        "{here:?}"
    );
    let request = groups
        .iter()
        .find(|g| g.title == "Recast · Request")
        .map(|g| g.rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>())
        .unwrap_or_default();
    // The node's own action, though `[recast]` declares it too.
    assert!(request.contains(&"Reveal insertion points"), "{request:?}");
    assert!(!here.contains(&"Editor"), "{here:?}");

    let mut app = recast(120);
    app.act(Action::CommandPalette);
    let Some(crate::app::Overlay::Palette(p)) = &app.state.overlay else {
        panic!("no palette");
    };
    let labels: Vec<String> = p.entries().into_iter().map(|e| e.label).collect();
    let first_request = labels
        .iter()
        .position(|l| l.starts_with("Recast · Request: "))
        .unwrap_or(usize::MAX);
    let first_other = labels
        .iter()
        .position(|l| !l.starts_with("Recast"))
        .unwrap_or(usize::MAX);
    assert!(
        labels.first().is_some_and(|l| l.starts_with("Recast: ")),
        "{labels:?}"
    );
    assert!(first_request < first_other, "{labels:?}");
    assert!(labels.contains(&"Recast · Request: Reveal insertion points".to_owned()));

    // ST5: Traffic is drawn from the tree too; its groups are its own.
    let app = traffic(120);
    let groups = crate::help::groups(&app.state.help_source());
    assert!(groups.iter().all(|g| !g.title.starts_with("Recast ·")));
    assert!(!app.state.palette_nodes().is_empty());
}
