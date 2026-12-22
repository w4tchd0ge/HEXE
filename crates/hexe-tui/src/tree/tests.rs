//! Tests for the tree builder, diff and snapshot format (ST1).

use std::borrow::Cow;
use std::collections::HashMap;

use hexe_core::graph::view::EntityRef;
use hexe_core::history::HistoryId;
use hexe_core::tree::{
    ActionKind, AgentExposure, ContextName, Count, KeyError, NodeAction, NodeId, NodeKey, NodeSpec,
    NodeState, Role, SpecIssue, TreeText, MAX_DEPTH, MAX_NODES, MAX_TEXT_BYTES,
};
use proptest::prelude::*;

use super::*;

/// Pins `tree` as the insta snapshot `tree__<view>__<scenario>` (the
/// capture file name without `.txt`).
fn assert_tree_snapshot(view: &str, scenario: &str, tree: &Tree) {
    let tree_text = snapshot(tree);
    insta::assert_snapshot!(format!("tree__{view}__{scenario}"), tree_text);
}

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn n(key: NodeKey, role: Role, label: &'static str) -> NodeSpec {
    NodeSpec::new(key, role, TreeText::hexe(label))
}

fn build(spec: NodeSpec) -> Tree {
    TreeBuilder::new().build(spec)
}

/// The §17 Recast outline, cut down.
fn recast() -> NodeSpec {
    let host: EntityRef = "host:app.example.test"
        .parse()
        .unwrap_or_else(|_| unreachable!("valid ref"));
    n(slot("root"), Role::Window, "HEXE")
        .child(n(
            slot("stats"),
            Role::Bar(hexe_core::tree::BarEdge::Top),
            "project · clock",
        ))
        .child(
            n(slot("recast"), Role::Place("recast".into()), "Recast")
                .context(ContextName::new("recast"))
                .child(
                    n(slot("tabs"), Role::TabList, "Recast tabs").child(
                        n(NodeKey::RecastTab(3), Role::Tab, "#3")
                            .value(TreeText::target("GET /login"))
                            .state(NodeState::SELECTED | NodeState::FOCUSABLE)
                            .action(
                                NodeAction::new("nav.confirm", "Select", ActionKind::Primary)
                                    .agent(AgentExposure::Read),
                            )
                            .action(NodeAction::new(
                                "recast.close_tab",
                                "Close",
                                ActionKind::Destructive,
                            )),
                    ),
                )
                .child(
                    n(slot("bar"), Role::Toolbar, "Cast bar")
                        .child(
                            n(slot("cast"), Role::Button, "Cast").action(NodeAction::new(
                                "recast.cast",
                                "Cast",
                                ActionKind::Primary,
                            )),
                        )
                        .child(
                            NodeSpec::new(
                                slot("target"),
                                Role::EntityRef(host),
                                TreeText::hexe("Target"),
                            )
                            .action(NodeAction::new(
                                "graph.pivot",
                                "Pivot",
                                ActionKind::Navigation,
                            )),
                        ),
                )
                .child(
                    n(
                        slot("request"),
                        Role::RequestView { editable: true },
                        "Request",
                    )
                    .value(TreeText::target("POST /login HTTP/1.1 · 312 B"))
                    .context(ContextName::new("editor"))
                    .child(
                        n(
                            NodeKey::Insertion {
                                start: 118,
                                end: 123,
                            },
                            Role::InsertionPoint,
                            "user",
                        )
                        .value(TreeText::target("alice")),
                    ),
                )
                .child(
                    n(slot("body"), Role::Document, "Body")
                        .value(TreeText::plugin("acme", "first line"))
                        .count(Count {
                            total: 10_000,
                            first_shown: 40,
                        }),
                ),
        )
        .child(n(slot("status"), Role::Status, "status line"))
}

#[test]
fn the_recast_outline_snapshot() {
    let tree = build(recast());
    assert_eq!(tree.problems(), []);
    assert_tree_snapshot("recast", "one-tab", &tree);
}

#[test]
fn capture_names() {
    assert_eq!(
        capture_file_name("recast", "one-tab").as_deref(),
        Some("tree__recast__one-tab.txt")
    );
    for (v, s) in [("", "x"), ("a_b", "x"), ("x", "A"), ("x", "../y")] {
        assert_eq!(capture_file_name(v, s), None, "{v} {s}");
    }
}

#[test]
fn every_node_hangs_where_its_ids_say() {
    let tree = build(recast());
    assert_eq!(tree.root().map(|r| r.id), NodeId::of_path(&[slot("root")]));
    for node in tree.nodes() {
        let path = tree.path(node);
        assert_eq!(NodeId::of_path(&path), Some(node.id));
        assert_eq!(tree.by_path(&path).map(|x| x.id), Some(node.id));
        assert_eq!(path.len(), usize::from(node.depth) + 1);
        for (i, c) in tree.children(node).iter().enumerate() {
            assert_eq!(tree.parent(c).map(|p| p.id), Some(node.id));
            assert_eq!(c.ordinal as usize, i);
            assert_eq!(c.depth, node.depth + 1);
        }
    }
    assert_eq!(tree.preorder().count(), tree.len());
    let first: Vec<_> = tree.preorder().take(3).map(|n| n.key.encoded()).collect();
    assert_eq!(first, ["root", "stats", "recast"]);
    assert!(tree
        .by_path(&[slot("root"), slot("recast"), slot("tabs")])
        .is_some());
    assert!(tree.by_path(&[slot("recast"), slot("tabs")]).is_none());
    assert!(tree.by_path(&[]).is_none());
}

#[test]
fn duplicate_siblings_are_dropped_and_reported() {
    let spec = n(slot("root"), Role::Window, "r")
        .child(n(slot("a"), Role::Group, "first").child(n(slot("x"), Role::Group, "x")))
        .child(n(slot("a"), Role::Group, "second").child(n(slot("y"), Role::Group, "y")))
        .child(n(slot("b"), Role::Group, "b"));
    let tree = build(spec);
    let root = NodeId::root(&slot("root"));
    assert_eq!(
        tree.problems(),
        [BuildProblem {
            at: root,
            issue: SpecIssue::DuplicateKey(slot("a")),
        }]
    );
    let labels: Vec<_> = tree.preorder().map(|n| n.label.text.as_str()).collect();
    assert_eq!(labels, ["r", "first", "x", "b"]);
    // Ordinals stay dense after the drop.
    let b = tree.by_path(&[slot("root"), slot("b")]);
    assert_eq!(b.map(|b| b.ordinal), Some(1));
}

#[test]
fn bad_keys_too_deep_and_too_many_are_reported() {
    let long = NodeSpec::new(
        NodeKey::plugin("p", "k".repeat(65)),
        Role::Group,
        TreeText::plugin("p", "x"),
    );
    let tree = build(n(slot("root"), Role::Window, "r").child(long));
    assert_eq!(tree.len(), 1);
    assert!(matches!(
        tree.problems(),
        [BuildProblem {
            issue: SpecIssue::BadKey(KeyError::PluginKeyTooLong(65)),
            ..
        }]
    ));

    // Far deeper than any stack would take recursively.
    let mut deep = n(slot("leaf"), Role::Group, "x");
    for _ in 0..100_000 {
        deep = n(slot("d"), Role::Group, "d").child(deep);
    }
    let tree = build(deep);
    assert_eq!(tree.len(), MAX_DEPTH + 1);
    assert!(tree
        .problems()
        .iter()
        .any(|p| p.issue == SpecIssue::TooDeep));

    let mut wide = n(slot("root"), Role::List, "r");
    wide.children = (0..MAX_NODES as u32 + 5)
        .map(|i| NodeSpec::new(NodeKey::Ordinal(i), Role::Row, TreeText::default()))
        .collect();
    let tree = build(wide);
    assert_eq!(tree.len(), MAX_NODES);
    assert_eq!(
        tree.problems()
            .iter()
            .filter(|p| p.issue == SpecIssue::TooManyNodes)
            .count(),
        1
    );
}

#[test]
fn texts_are_capped() {
    let big = "x".repeat(MAX_TEXT_BYTES * 2);
    let spec = NodeSpec::new(slot("root"), Role::Document, TreeText::target(big.clone()))
        .value(TreeText::target(big));
    let tree = build(spec);
    let root = tree.root();
    assert!(root.is_some_and(|r| r.label.text.len() <= MAX_TEXT_BYTES));
    assert!(root.is_some_and(|r| r
        .value
        .as_ref()
        .is_some_and(|v| v.text.len() <= MAX_TEXT_BYTES)));
}

#[test]
fn untrusted_text_cannot_forge_the_snapshot() {
    let evil = "a\nWindow \"x\" #root\u{1b}[31m╭─│\u{202e}»\\\"";
    assert_eq!(
        escape_untrusted(evil),
        "a\\x0AWindow \\u{22}x\\u{22} #root\\x1B[31m\\u{256D}\\u{2500}\\u{2502}\\u{202E}\\u{BB}\\\\\\u{22}"
    );
    let spec = n(slot("root"), Role::Window, "r").child(
        NodeSpec::new(
            NodeKey::Slot(Cow::Owned("k\u{200b}".into())),
            Role::Row,
            TreeText::target(evil),
        )
        .value(TreeText::plugin("p\n", evil)),
    );
    let text = snapshot(&build(spec));
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(!text.chars().any(|c| c.is_control() && c != '\n'));
    assert!(text.contains("#k\\u{200B}"), "{text}");
    assert!(text.contains("plugin(p\\x0A)«"), "{text}");
}

#[test]
fn diff_names_what_changed() {
    let a = build(recast());
    assert!(diff(&a, &a).is_empty());

    let mut spec = recast();
    // Retitle the status line, drop the stats bar, add a toast.
    spec.children.retain(|c| c.key != slot("stats"));
    if let Some(status) = spec.children.iter_mut().find(|c| c.key == slot("status")) {
        status.label = TreeText::hexe("saved");
        status.children.push(NodeSpec::new(
            slot("toast"),
            Role::Alert,
            TreeText::target("ok"),
        ));
    }
    let b = build(spec);
    let id = |p: &[NodeKey]| NodeId::of_path(p).unwrap_or(NodeId(0));
    let d = diff(&a, &b);
    assert_eq!(
        d.added,
        [id(&[slot("root"), slot("status"), slot("toast")])]
    );
    assert_eq!(d.removed, [id(&[slot("root"), slot("stats")])]);
    assert_eq!(d.changed, [id(&[slot("root"), slot("status")])]);
    assert_eq!(
        d.children_changed,
        [id(&[slot("root")]), id(&[slot("root"), slot("status")])]
    );
}

#[test]
fn ids_survive_reordering_and_scrolling() {
    let rows = |ids: &[i64]| {
        let mut list = n(slot("list"), Role::Table, "History");
        list.children = ids
            .iter()
            .map(|&i| {
                NodeSpec::new(
                    NodeKey::History(HistoryId(i)),
                    Role::Row,
                    TreeText::hexe(""),
                )
            })
            .collect();
        build(n(slot("root"), Role::Window, "r").child(list))
    };
    let (a, b) = (rows(&[1, 2, 3]), rows(&[2, 3, 4]));
    let d = diff(&a, &b);
    let row = |i| NodeId::of_path(&[slot("root"), slot("list"), NodeKey::History(HistoryId(i))]);
    assert_eq!(d.added, row(4).into_iter().collect::<Vec<_>>());
    assert_eq!(d.removed, row(1).into_iter().collect::<Vec<_>>());
    assert!(d.changed.is_empty());
}

// ----- property tests -----

fn small_key() -> impl Strategy<Value = NodeKey> + Clone {
    prop_oneof![
        prop::sample::select(vec!["a", "b", "c"]).prop_map(NodeKey::slot),
        (0u32..3).prop_map(NodeKey::Ordinal),
        (0u64..3).prop_map(NodeKey::RecastTab),
    ]
}

fn any_key() -> impl Strategy<Value = NodeKey> + Clone {
    prop_oneof![
        any::<String>().prop_map(|s| NodeKey::Slot(Cow::Owned(s))),
        (any::<String>(), any::<String>()).prop_map(|(p, k)| NodeKey::plugin(p, k)),
        any::<u32>().prop_map(NodeKey::Ordinal),
        any::<i64>().prop_map(|i| NodeKey::History(HistoryId(i))),
        (any::<u32>(), any::<u32>()).prop_map(|(start, end)| NodeKey::Insertion { start, end }),
    ]
}

fn leaf(key: impl Strategy<Value = NodeKey>) -> impl Strategy<Value = NodeSpec> {
    (
        key,
        prop::sample::select(vec!["x", "y"]),
        0u16..0x800,
        prop::option::of(prop::sample::select(vec!["1", "2"])),
    )
        .prop_map(|(key, label, state, value)| {
            let mut s = NodeSpec::new(key, Role::Group, TreeText::hexe(label))
                .state(NodeState::from_bits_truncate(state));
            s.value = value.map(TreeText::target);
            s
        })
}

fn spec_tree(
    key: impl Strategy<Value = NodeKey> + Clone + 'static,
) -> impl Strategy<Value = NodeSpec> {
    leaf(key.clone()).prop_recursive(4, 48, 4, move |inner| {
        (leaf(key.clone()), prop::collection::vec(inner, 0..4)).prop_map(|(mut n, c)| {
            n.children = c;
            n
        })
    })
}

fn rooted(children: Vec<NodeSpec>) -> NodeSpec {
    let mut r = n(slot("root"), Role::Window, "r");
    r.children = children;
    r
}

type Model = HashMap<NodeId, (Node, Vec<NodeId>)>;

fn model(t: &Tree) -> Model {
    t.nodes()
        .iter()
        .map(|n| {
            (
                n.id,
                (n.clone(), t.children(n).iter().map(|c| c.id).collect()),
            )
        })
        .collect()
}

proptest! {
    #[test]
    fn diff_applied_to_a_yields_b(
        a in prop::collection::vec(spec_tree(small_key()), 0..4),
        b in prop::collection::vec(spec_tree(small_key()), 0..4),
    ) {
        let (ta, tb) = (build(rooted(a)), build(rooted(b)));
        let d = diff(&ta, &tb);
        let mut m = model(&ta);
        let want = model(&tb);
        for id in &d.removed {
            prop_assert!(m.remove(id).is_some());
        }
        for id in &d.added {
            prop_assert!(!m.contains_key(id));
            let e = want.get(id).cloned();
            prop_assert!(e.is_some());
            if let Some(e) = e { m.insert(*id, e); }
        }
        for id in &d.changed {
            let (old, new) = (m.get(id), want.get(id));
            prop_assert!(matches!((old, new), (Some(o), Some(w)) if !o.0.same_content(&w.0)));
            if let (Some(slot), Some(w)) = (m.get_mut(id), new) { slot.0 = w.0.clone(); }
        }
        for id in &d.children_changed {
            if let (Some(slot), Some(w)) = (m.get_mut(id), want.get(id)) { slot.1 = w.1.clone(); }
        }
        prop_assert_eq!(m.len(), want.len());
        for (id, (node, kids)) in &want {
            let got = m.get(id);
            prop_assert!(got.is_some_and(|(n, k)| n.same_content(node) && k == kids));
        }
    }

    #[test]
    fn building_any_spec_never_panics(
        keys in prop::collection::vec(any_key(), 0..12),
        labels in prop::collection::vec(any::<String>(), 12),
        deep in spec_tree(any_key()),
    ) {
        let mut root = rooted(vec![deep]);
        for (k, l) in keys.into_iter().zip(labels) {
            root.children.push(NodeSpec::new(k, Role::Row, TreeText::target(l.clone())).value(TreeText::plugin(l, "v")));
        }
        let _ = root.validate();
        let tree = build(root);
        let text = snapshot(&tree);
        prop_assert_eq!(text.lines().count(), tree.len());
        prop_assert!(!text.chars().any(|c| c.is_control() && c != '\n'));
        prop_assert!(diff(&tree, &tree).is_empty());
        for node in tree.nodes() {
            prop_assert_eq!(tree.by_path(&tree.path(node)).map(|n| n.id), Some(node.id));
        }
    }
}
