//! ST3: the dispatcher's rules (`semantic-tree.md` §7–§9): resolution
//! order along the focus path, a probe's chain tree, unbound chords,
//! disabled actions, modal and hidden focus, focus restored by identity,
//! and mouse → node through the hit map.

use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use hexe_core::tree::{ActionKind, ActionName, NodeAction, NodeKey, NodeSpec, NodeState, Role};
use hexe_core::tree::{ContextName, TreeText};
use ratatui::layout::Rect;

use super::*;
use crate::hit::{ClickConfig, ClickTracker, HitMap};
use crate::keymap::KeyChord;
use crate::ui::roles::Part;

fn n(key: &'static str, role: Role) -> NodeSpec {
    NodeSpec::new(NodeKey::slot(key), role, TreeText::hexe(key))
}

fn act(name: &'static str, kind: ActionKind) -> NodeAction {
    NodeAction::new(name, name, kind)
}

/// `root/lens/{pane, other}`: the lens (context `recast`) and the focused
/// pane (context `editor`) both offer `recast.cast`; the pane's runs
/// `CastRequest`, the lens's `RecastNewTab`. The lens alone offers
/// `recast.tab_close`.
fn lens(pane_state: NodeState) -> (LensTree, NodeId, NodeId) {
    let root = NodeId::root(&root_key());
    let lens_id = root.child(&NodeKey::slot("lens"));
    let pane_id = lens_id.child(&NodeKey::slot("pane"));
    let spec = n("lens", Role::Group)
        .context(ContextName::new("recast"))
        .action(act("recast.cast", ActionKind::Secondary))
        .action(act("recast.tab_close", ActionKind::Secondary))
        .child(
            n("pane", Role::RequestView { editable: true })
                .context(ContextName::new("editor"))
                .state(pane_state)
                .action(act("recast.cast", ActionKind::Primary)),
        )
        .child(n("other", Role::ResponseView).state(NodeState::FOCUSABLE));
    let resolve = vec![
        (
            lens_id,
            ActionName::new("recast.cast"),
            Action::RecastNewTab,
        ),
        (
            lens_id,
            ActionName::new("recast.tab_close"),
            Action::RecastCloseTab,
        ),
        (pane_id, ActionName::new("recast.cast"), Action::CastRequest),
    ];
    (LensTree { spec, resolve }, lens_id, pane_id)
}

fn focused_pane() -> NodeState {
    NodeState::FOCUSABLE | NodeState::FOCUSED
}

#[test]
fn the_focus_path_runs_from_the_root_to_the_focused_node() {
    let (l, lens_id, pane_id) = lens(focused_pane());
    let v = View::ported(l);
    let ids: Vec<_> = v.focus().iter().map(|n| n.id).collect();
    assert_eq!(ids, [NodeId::root(&root_key()), lens_id, pane_id]);
    assert_eq!(
        v.focus_path(),
        [root_key(), NodeKey::slot("lens"), NodeKey::slot("pane")]
    );
    // The chain: the contexts along the path, deepest first.
    assert_eq!(v.chain(), [Context::Editor, Context::Recast]);
}

#[test]
fn the_deepest_node_that_offers_an_action_runs_it() {
    let (l, _, pane_id) = lens(focused_pane());
    let v = View::ported(l);
    assert_eq!(
        v.on_focus_path("recast.cast"),
        Some((pane_id, &Action::CastRequest))
    );
    // The keymap's action for the chord, run through the tree.
    assert_eq!(v.key(Action::CastRequest), Action::CastRequest);
    // An action only the ancestor offers runs there.
    assert_eq!(v.key(Action::RecastCloseTab), Action::RecastCloseTab);
}

#[test]
fn an_unfocused_pane_leaves_the_action_to_its_ancestor() {
    let (l, lens_id, _) = lens(NodeState::FOCUSABLE);
    let v = View::ported(l);
    assert_eq!(v.chain(), [Context::Recast]);
    assert_eq!(
        v.on_focus_path("recast.cast"),
        Some((lens_id, &Action::RecastNewTab))
    );
}

#[test]
fn a_disabled_node_offers_nothing_and_its_ancestor_takes_the_key() {
    let (l, lens_id, pane_id) = lens(focused_pane() | NodeState::DISABLED);
    let v = View::ported(l);
    assert_eq!(v.resolve(pane_id, "recast.cast"), None);
    assert_eq!(
        v.on_focus_path("recast.cast"),
        Some((lens_id, &Action::RecastNewTab))
    );
}

#[test]
fn a_chord_no_node_offers_keeps_the_keymaps_action() {
    let (l, _, _) = lens(focused_pane());
    let v = View::ported(l);
    // Bound in `global`, offered by no node: the keymap's own.
    assert_eq!(v.key(Action::CommandPalette), Action::CommandPalette);
    // An unbound chord types (text entry) unchanged.
    let typed = KeyChord::from_key_event(&crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('a'),
        KeyModifiers::NONE,
    ));
    if let Some(c) = typed {
        assert_eq!(v.key(Action::Key(c)), Action::Key(c));
    }
}

#[test]
fn an_action_the_table_lacks_never_resolves() {
    let (mut l, _, pane_id) = lens(focused_pane());
    l.resolve.retain(|(id, _, _)| *id != pane_id);
    let v = View::ported(l);
    assert_eq!(v.resolve(pane_id, "recast.cast"), None);
    // …and a table entry for an action the node does not offer neither.
    let (mut l, _, pane_id) = lens(focused_pane());
    l.resolve.push((
        pane_id,
        ActionName::new("recast.tab_close"),
        Action::RecastNewTab,
    ));
    let v = View::ported(l);
    assert_eq!(v.resolve(pane_id, "recast.tab_close"), None);
    assert_eq!(v.key(Action::RecastCloseTab), Action::RecastCloseTab);
}

/// ST6.2: the test probes' trees stand for their chain exactly (the
/// `Opaque` shim is gone); a chord no node offers keeps the keymap's
/// action.
#[test]
fn a_chain_tree_stands_for_its_chain() {
    for chain in [
        vec![],
        vec![Context::Proxy],
        vec![Context::List, Context::Proxy],
        vec![Context::TextInput, Context::List, Context::Proxy],
    ] {
        let v = View::ported(chain_tree("probe", "Probe", &chain));
        assert_eq!(v.chain(), chain, "{chain:?}");
        assert_eq!(v.tree().problems(), [], "{chain:?}");
        assert_eq!(
            v.focus_path().get(1),
            Some(&NodeKey::slot("probe")),
            "{chain:?}"
        );
        assert_eq!(v.key(Action::ToggleIntercept), Action::ToggleIntercept);
    }
}

/// ST6.2: `LensTree::from_window` takes the view out of a whole-window
/// spec, and a childless root whole (no panic).
#[test]
fn from_window_takes_the_view() {
    let window = n("root", Role::Window).child(n("view", Role::Region));
    assert_eq!(
        LensTree::from_window(window, Vec::new()).spec.key,
        NodeKey::slot("view")
    );
    assert_eq!(
        LensTree::from_window(n("root", Role::Window), Vec::new())
            .spec
            .key,
        NodeKey::slot("root")
    );
}

#[test]
fn a_modal_node_traps_the_focus() {
    let (mut l, lens_id, _) = lens(focused_pane());
    l.spec = l.spec.child(
        n("dialog", Role::Dialog)
            .state(NodeState::MODAL | NodeState::FOCUSED)
            .child(
                n("name", Role::TextInput)
                    .state(NodeState::FOCUSABLE | NodeState::FOCUSED)
                    .context(ContextName::new("text_input")),
            ),
    );
    let v = View::ported(l);
    let name = lens_id
        .child(&NodeKey::slot("dialog"))
        .child(&NodeKey::slot("name"));
    assert_eq!(v.focus().last().map(|n| n.id), Some(name));
    assert_eq!(v.chain(), [Context::TextInput, Context::Recast]);
    // The pane behind the dialog takes no key: the lens does.
    assert_eq!(v.key(Action::CastRequest), Action::RecastNewTab);
    assert_eq!(
        v.on_focus_path("recast.cast").map(|(id, _)| id),
        Some(lens_id)
    );
}

#[test]
fn a_hidden_node_never_has_the_focus() {
    let (mut l, lens_id, _) = lens(NodeState::FOCUSABLE);
    l.spec = l.spec.child(
        n("settings", Role::Region)
            .state(NodeState::HIDDEN | NodeState::FOCUSED)
            .context(ContextName::new("cast_settings")),
    );
    let v = View::ported(l);
    assert_eq!(v.focus().last().map(|n| n.id), Some(lens_id));
}

/// `root/list/{a, b, c}`.
fn list(keys: &[&'static str]) -> crate::tree::Tree {
    let mut l = n("list", Role::List);
    for k in keys {
        l = l.child(n(k, Role::ListItem));
    }
    crate::tree::TreeBuilder::new().build(n("root", Role::Window).child(l))
}

#[test]
fn focus_is_restored_by_identity() {
    let path = |k: &'static str| {
        vec![
            NodeKey::slot("root"),
            NodeKey::slot("list"),
            NodeKey::slot(k),
        ]
    };
    let old = list(&["a", "b", "c"]);
    // Still there (moved): the same node.
    assert_eq!(
        restore(&old, &list(&["c", "b", "a"]), &path("b")),
        path("b")
    );
    // Gone: the next sibling in the old order…
    assert_eq!(restore(&old, &list(&["a", "c"]), &path("b")), path("c"));
    // …else the previous one…
    assert_eq!(restore(&old, &list(&["a"]), &path("c")), path("a"));
    // …else the parent.
    assert_eq!(
        restore(&old, &list(&[]), &path("b")),
        vec![NodeKey::slot("root"), NodeKey::slot("list")]
    );
    // A lost parent: its own parent (the root is always kept).
    let bare = crate::tree::TreeBuilder::new().build(n("root", Role::Window));
    assert_eq!(
        restore(&old, &bare, &path("a")),
        vec![NodeKey::slot("root")]
    );
}

#[test]
fn a_controls_gesture_comes_from_its_role_and_actions() {
    let root = NodeId::root(&NodeKey::slot("b"));
    let spec = n("b", Role::Button).action(act("recast.cast", ActionKind::Primary));
    let t = crate::tree::TreeBuilder::new().build(spec);
    let table = vec![(root, ActionName::new("recast.cast"), Action::CastRequest)];
    let Some(b) = t.root() else { panic!("no root") };
    assert_eq!(
        gesture(b, Actions(&table), false),
        Some(HitTarget::Button(Box::new(Action::CastRequest)))
    );
    assert_eq!(
        gesture(b, Actions(&table), true),
        Some(crate::tools::recast::bar::spot_hit(&Action::CastRequest))
    );
    // A paragraph takes no press; nor does a button whose action the
    // table lacks.
    let p = crate::tree::TreeBuilder::new().build(n("p", Role::Paragraph));
    assert_eq!(
        p.root().and_then(|p| gesture(p, Actions(&table), false)),
        None
    );
    assert_eq!(gesture(b, Actions(&[]), false), None);
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

#[test]
fn the_mouse_meets_a_node_through_its_gesture() {
    let id = NodeId::root(&NodeKey::slot("cast"));
    let inert = NodeId::root(&NodeKey::slot("note"));
    let mut hits = HitMap::new();
    let button = HitTarget::Button(Box::new(Action::CastRequest));
    hits.place_node(Rect::new(0, 0, 4, 1), id, Part::Body, Some(button.clone()));
    hits.place_node(Rect::new(5, 0, 4, 1), inert, Part::Body, None);
    // Recorded as the node, in the layout map and the regions.
    assert_eq!(hits.node_at(1, 0), Some(id));
    assert_eq!(hits.node_at(6, 0), Some(inert));
    assert_eq!(hits.node_at(20, 0), None);
    assert_eq!(
        hits.regions().first().map(|(_, t)| t),
        Some(&HitTarget::Node(id))
    );
    assert_eq!(hits.layout().len(), 2);
    // Met as its gesture.
    assert_eq!(hits.hit(1, 0), Some(&button));
    assert_eq!(hits.hit(6, 0), Some(&HitTarget::Node(inert)));
    // A press runs the node's action; a press on an inert node is a
    // plain click on it.
    let clock = crate::hit::tests::FakeClock::new();
    let mut clicks = ClickTracker::new(clock, ClickConfig::default());
    let down = MouseEventKind::Down(MouseButton::Left);
    assert_eq!(
        clicks.translate(&mouse(down, 1, 0), &hits),
        Some(Action::CastRequest)
    );
    clicks.translate(&mouse(MouseEventKind::Up(MouseButton::Left), 1, 0), &hits);
    clock_gap(&mut clicks, &hits);
    match clicks.translate(&mouse(down, 6, 0), &hits) {
        Some(Action::Click(at)) => assert_eq!(at.target, Some(HitTarget::Node(inert))),
        other => panic!("{other:?}"),
    }
}

/// A release far away, so the next press starts a new click sequence.
fn clock_gap<C: crate::hit::Clock>(clicks: &mut ClickTracker<C>, hits: &HitMap) {
    clicks.translate(&mouse(MouseEventKind::Up(MouseButton::Left), 30, 0), hits);
}

/// Rule 12: `Tab` on the focused `Field(Path)` runs the role's completion
/// (as `focus.next` or as a bare Tab typed into it); elsewhere it stays
/// Tab. A press on the field never completes, and help's table says the
/// action rides `focus.next`.
#[test]
fn tab_on_a_focused_path_field_completes() {
    let root = NodeId::root(&root_key());
    let lens_id = root.child(&NodeKey::slot("lens"));
    let field_id = lens_id.child(&NodeKey::slot("path"));
    let build = |focused: bool, role: Role| {
        let mut resolve = Vec::new();
        let mut field = NodeSpec::new(NodeKey::slot("path"), role.clone(), TreeText::hexe("Path"))
            .state(NodeState::FOCUSABLE);
        if focused {
            field = field.state(NodeState::FOCUSED);
        }
        if crate::ui::roles::field::is_path(&role) {
            field = crate::ui::roles::field::with_complete(field, field_id, &mut resolve);
        }
        let spec = n("lens", Role::Dialog)
            .context(ContextName::new("text_input"))
            .state(NodeState::FOCUSED)
            .child(field);
        View::ported(LensTree { spec, resolve })
    };
    let tab = Action::Key(KeyChord::new(
        crate::keymap::Mods::NONE,
        crate::keymap::chord::Key::Tab,
    ));
    let path = build(true, crate::ui::roles::field::PATH);
    assert_eq!(path.key(Action::FocusNext), Action::FieldComplete);
    assert_eq!(path.key(tab.clone()), Action::FieldComplete);
    assert_eq!(path.key(Action::FocusPrev), Action::FocusPrev);
    // Not focused (the dialog is): Tab is Tab.
    let unfocused = build(false, crate::ui::roles::field::PATH);
    assert_eq!(unfocused.key(Action::FocusNext), Action::FocusNext);
    // A text field has no completion.
    let text = build(
        true,
        Role::Field(hexe_core::field::FieldKind::Text {
            max: 64,
            default: String::new(),
            hint: String::new(),
        }),
    );
    assert_eq!(text.key(Action::FocusNext), Action::FocusNext);
    assert_eq!(text.key(tab.clone()), tab);
    // A press on the path field is not a completion.
    let node = path.tree().get(field_id).cloned();
    assert!(
        node.is_some_and(|n| gesture(&n, path.actions(), false).is_none()),
        "a press never completes"
    );
    assert_eq!(rides(crate::ui::roles::field::COMPLETE), Some("focus.next"));
}

/// `root/lens/{list{filter?}, request{find}, response{find}}` with
/// `focus` focused: a list (with or without a filter of its own) beside
/// two message panes, each with the message role's bottom bar.
fn searchable(focus: &'static str, list_filter: bool, modal: bool) -> View {
    use crate::action::FindCmd;
    let root = NodeId::root(&root_key());
    let lens_id = root.child(&NodeKey::slot("lens"));
    let state = |key: &str| {
        if key == focus {
            NodeState::FOCUSABLE | NodeState::FOCUSED
        } else {
            NodeState::FOCUSABLE
        }
    };
    let mut resolve = Vec::new();
    let mut list = n("list", Role::List).state(state("list"));
    if list_filter {
        list = list.action(act("nav.search", ActionKind::Secondary));
        resolve.push((
            lens_id.child(&NodeKey::slot("list")),
            ActionName::new("nav.search"),
            Action::Search,
        ));
    }
    let mut pane = |key: &'static str, role: Role, response: bool| {
        let id = lens_id.child(&NodeKey::slot(key));
        resolve.push((
            id.child(&NodeKey::slot("find")),
            ActionName::new("find.open"),
            Action::PaneFind {
                response,
                cmd: FindCmd::Open,
            },
        ));
        n(key, role)
            .state(state(key))
            .child(n("find", Role::SearchBox).action(act("find.open", ActionKind::Primary)))
    };
    let request = pane("request", Role::RequestView { editable: true }, false);
    let response = pane("response", Role::ResponseView, true);
    let mut spec = n("lens", Role::Group)
        .child(list)
        .child(request)
        .child(response);
    if modal {
        spec = spec.child(
            n("dialog", Role::Dialog)
                .state(NodeState::MODAL)
                .child(n("name", Role::TextInput).state(focused_pane())),
        );
    }
    View::ported(LensTree { spec, resolve })
}

/// Rule 12, user decision 2026-12-21 ("Ctrl+F starts the search
/// everywhere"): `find.open` goes to the search of whatever has the
/// focus, decided by the roles in the tree.
#[test]
fn find_open_goes_to_the_search_of_the_focus() {
    use crate::action::FindCmd;
    let open = |response| {
        Some(Action::PaneFind {
            response,
            cmd: FindCmd::Open,
        })
    };
    // A message pane: its own bottom bar, not its neighbour's.
    assert_eq!(searchable("request", true, false).find_open(), open(false));
    assert_eq!(searchable("response", true, false).find_open(), open(true));
    // The bar's own field has the focus: the same bar again.
    let v = searchable("response", false, false);
    assert_eq!(v.find_open(), open(true));
    // A list with a filter: the filter.
    assert_eq!(
        searchable("list", true, false).find_open(),
        Some(Action::Search)
    );
    // A list without one has no search of its own (the app asks the
    // tool for a filter first); the first message in view is the last
    // resort.
    let v = searchable("list", false, false);
    assert_eq!(v.find_open(), None);
    assert_eq!(v.find_any(), open(false));
    // A dialog traps the focus: nothing behind it is searched.
    let v = searchable("list", true, true);
    assert_eq!(v.find_open(), None);
    assert_eq!(v.find_any(), None);
    // Nothing searchable at all.
    let (l, _, _) = lens(focused_pane());
    let v = View::ported(l);
    assert_eq!(v.find_open(), None);
    assert_eq!(v.find_any(), None);
}

/// A view's page stands on the rail in one of the bar's slots, and a slot
/// adds no segment to an id (§8.2): what the finishing pass gives a node
/// there (the larger editor of a text field, an entity's pivot) resolves
/// as it does in the view itself.
#[test]
fn a_page_on_the_rail_resolves_what_its_nodes_are_given() {
    use hexe_core::graph::view::EntityRef;
    use hexe_core::tree::{BarEdge, SlotPos};
    let host = EntityRef::from_node(hexe_core::graph::NodeId::Host("a.test".into()));
    let page = n("page", Role::List)
        .child(n("filter", Role::SearchBox).state(focused_pane()))
        .child(n("row", Role::Button).entity(host));
    let rail = n("rail", Role::Bar(BarEdge::Left))
        .child(n("mid", Role::BarSlot(SlotPos::Mid)).child(page));
    let (tree, _, _) = lens(NodeState::FOCUSABLE);
    let view = View::ported(tree).with_shell(ShellNodes {
        nodes: vec![rail],
        resolve: Vec::new(),
    });
    let page = NodeId::root(&root_key())
        .child(&NodeKey::slot("rail"))
        .child(&NodeKey::slot("page"));
    for (key, action) in [("filter", Action::FieldExpand), ("row", Action::PivotOpen)] {
        let id = page.child(&NodeKey::slot(key));
        assert_eq!(view.resolve(id, action.id()), Some(&action), "{key}");
    }
    assert_eq!(view.key(Action::FieldExpand), Action::FieldExpand);
}
