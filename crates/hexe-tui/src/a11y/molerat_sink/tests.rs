//! ST4 (feature `a11y`): the molerat mapping and the API facts the sink
//! relies on, without a bus (`Molerat::new`).

use std::time::{Duration, Instant};

use hexe_core::tree::{
    ActionKind, AgentExposure, Count, NodeAction, NodeKey, NodeSpec, NodeState, Role, TreeText,
};
use molerat::accesskit::{Action, ActionData, ActionRequest, TreeId, TreeUpdate};

use super::*;
use crate::tree::TreeBuilder;

fn tree() -> ExportTree {
    let mut list = NodeSpec::new(NodeKey::slot("rows"), Role::List, TreeText::hexe("Rows"))
        .count(Count {
            total: 40,
            first_shown: 5,
        })
        .action(
            NodeAction::new("recast.tab_next", "Next", ActionKind::Primary)
                .agent(AgentExposure::Read),
        )
        .action(
            NodeAction::new("recast.tab_prev", "Previous", ActionKind::Navigation)
                .agent(AgentExposure::Read),
        );
    for i in 0..2u32 {
        let mut row = NodeSpec::new(NodeKey::Ordinal(i), Role::ListItem, TreeText::hexe("Row"))
            .value(TreeText::target("GET /a"));
        if i == 1 {
            row = row.state(NodeState::FOCUSED | NodeState::SELECTED | NodeState::READ_ONLY);
        }
        list = list.child(row);
    }
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(list);
    ExportTree::of(&TreeBuilder::new().build(root))
}

fn last(m: &Molerat<NodeRequest>) -> TreeUpdate {
    match m.last_update() {
        Some(u) => u.clone(),
        None => panic!("nothing published"),
    }
}

fn node_id(u: &TreeUpdate, label: &str) -> accesskit::NodeId {
    match u.nodes.iter().find(|(_, n)| n.label() == Some(label)) {
        Some((id, _)) => *id,
        None => panic!("no {label}"),
    }
}

#[test]
fn roles_names_states_and_the_list_window_map_to_accesskit() {
    let mut m = Molerat::<NodeRequest>::new("HEXE");
    publish(&mut m, &tree());
    let u = last(&m);
    let list = u.nodes.iter().find(|(_, n)| n.label() == Some("Rows"));
    let Some((_, list)) = list else {
        panic!("no list")
    };
    assert_eq!(list.role(), accesskit::Role::List);
    assert_eq!(list.size_of_set(), Some(40));
    let rows: Vec<_> = u
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == accesskit::Role::ListItem)
        .collect();
    assert_eq!(rows.len(), 2);
    // Zero-based in AccessKit: rows 6 and 7 of 40.
    let pos: Vec<Option<usize>> = rows.iter().map(|(_, n)| n.position_in_set()).collect();
    assert_eq!(pos, [Some(5), Some(6)]);
    let focused = rows.get(1).map(|(id, _)| *id);
    assert_eq!(Some(u.focus), focused);
    assert!(rows
        .get(1)
        .is_some_and(|(_, n)| n.is_read_only() && n.is_selected() == Some(true)));
    assert!(rows
        .first()
        .is_some_and(|(_, n)| n.class_name() == Some("hexe-untrusted")));
}

/// The API fact the design rests on (decision 2026-12-17): requests reach
/// the handlers after `publish`, and are dropped after `update`.
#[test]
fn requests_reach_the_handler_after_publish_but_not_after_update() {
    let mut m = Molerat::<NodeRequest>::new("HEXE");
    publish(&mut m, &tree());
    let u = last(&m);
    let list = node_id(&u, "Rows");
    let click = ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: list,
        data: None,
    };
    assert!(m.handle_action(click.clone()));
    let custom = ActionRequest {
        action: Action::CustomAction,
        target_tree: TreeId::ROOT,
        target_node: list,
        data: Some(ActionData::CustomAction(0)),
    };
    assert!(m.handle_action(custom));
    let got: Vec<String> = m.messages().map(|r| r.action.to_string()).collect();
    assert_eq!(got, ["recast.tab_next", "recast.tab_prev"]);
    m.update(u);
    assert!(!m.handle_action(click), "update() clears the handlers");
}

#[test]
fn the_thread_publishes_and_a_panic_there_is_contained() {
    let mut sink = match MoleratSink::spawn_with(|| Molerat::new("HEXE")) {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    };
    sink.publish(&tree());
    assert!(sink.take_requests().is_empty());
    assert_eq!(sink.failure(), None);
    let broken = match MoleratSink::spawn_with(|| panic!("D-Bus went away")) {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    };
    let until = Instant::now() + Duration::from_secs(5);
    while broken.failure().is_none() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    let why = broken.failure().unwrap_or_default();
    assert!(why.contains("D-Bus went away"), "{why}");
}

/// The ST4 spike's live probe (needs a session bus with AT-SPI, e.g. under
/// `dbus-run-session` with `org.a11y.Status.IsEnabled` set; see
/// `docs/arch/semantic-tree.md` §11 "Spike"): publishes a small tree
/// through the real AT-SPI adapter and writes `published`, then each
/// action request that reaches the handler, to `HEXE_A11Y_PROBE_OUT`.
#[test]
#[ignore = "needs a session bus with AT-SPI"]
fn live_atspi_probe() {
    use std::io::Write as _;
    let out = std::env::var("HEXE_A11Y_PROBE_OUT").unwrap_or_else(|_| "/dev/null".into());
    let secs: u64 = std::env::var("HEXE_A11Y_PROBE_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    let mut file = match std::fs::File::create(&out) {
        Ok(f) => f,
        Err(e) => panic!("{e}"),
    };
    let mut sink = match MoleratSink::spawn() {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    };
    sink.publish(&tree());
    let _ = writeln!(file, "published");
    let until = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < until {
        for r in sink.take_requests() {
            let _ = writeln!(file, "request {} {}", r.node, r.action);
        }
        if let Some(why) = sink.failure() {
            let _ = writeln!(file, "failed {why}");
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
