//! Layout tree tests: golden equality with the pre-PL1 flat `PaneSet`
//! arithmetic (kept here as an oracle), the nested forms, edits, the
//! persisted grammar and hostile input.

use proptest::prelude::*;
use ratatui::layout::{Constraint, Layout, Rect};

use super::grammar::{parse, TreeError};
use super::*;
use crate::shell::Geometry;

/// The pre-PL1 `PaneSet::rects_in` (the oracle).
fn old_rects(axis: Orientation, pcts: &[u16], area: Rect, shell: Geometry) -> Vec<Rect> {
    let rows = axis == Orientation::Rows || area.width < STACK_BELOW;
    let c: Vec<Constraint> = pcts.iter().map(|p| Constraint::Percentage(*p)).collect();
    let mut r = if rows {
        Layout::vertical(c)
    } else {
        Layout::horizontal(c)
    }
    .split(area)
    .to_vec();
    if !rows {
        shell.carve_cols(&mut r);
    }
    r
}

/// The pre-PL1 `PaneSet::gutters_in` (the oracle).
fn old_gutters(axis: Orientation, pcts: &[u16], area: Rect, shell: Geometry) -> Vec<(usize, Rect)> {
    let rects = old_rects(axis, pcts, area, shell);
    let rows = axis == Orientation::Rows || area.width < STACK_BELOW;
    let mut out = Vec::new();
    for b in 0..rects.len().saturating_sub(1) {
        let (first, next) = (rects[b], rects[b + 1]);
        if rows {
            if first.height == 0 || next.height == 0 {
                continue;
            }
            let y = shell.hgutter_y(first, next);
            out.push((b, Rect::new(first.x, y, first.width.min(next.width), 1)));
        } else {
            if first.width == 0 || next.width == 0 {
                continue;
            }
            out.push((b, shell.vgutter(first, next)));
        }
    }
    out
}

const SHELLS: [Geometry; 2] = [Geometry::Flush, Geometry::Drawn];
const AXES: [Orientation; 2] = [Orientation::Cols, Orientation::Rows];

#[test]
fn flat_tree_matches_the_old_paneset_at_every_size() {
    for pcts in [&[50u16, 50][..], &[70, 30], &[34, 33, 33], &[60, 25, 15]] {
        for axis in AXES {
            let pcts: &'static [u16] = Box::leak(pcts.to_vec().into_boxed_slice());
            let tree = LayoutTree::flat(axis, pcts, pcts.len());
            for shell in SHELLS {
                for w in [0u16, 1, 10, 59, 79, 80, 81, 120, 199] {
                    for h in [0u16, 3, 16, 24, 45] {
                        let area = Rect::new(2, 1, w, h);
                        let f = tree.fit(area, shell);
                        assert_eq!(f.rects, old_rects(axis, pcts, area, shell), "{w}x{h}");
                        assert_eq!(
                            f.gutter_rects(),
                            old_gutters(axis, pcts, area, shell),
                            "{w}x{h}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn flat_resize_matches_the_old_arithmetic() {
    let area = Rect::new(0, 0, 100, 30);
    let mut tree = LayoutTree::flat(Orientation::Cols, &[50, 50], 2);
    assert!(tree.resize(0, 10, area));
    assert_eq!(tree.root_shares(), vec![60, 40]);
    // Clamped at the 6-column minimum.
    assert!(tree.resize(0, 500, area));
    assert_eq!(tree.root_shares(), vec![94, 6]);
    assert!(tree.resize(0, -500, area));
    assert_eq!(tree.root_shares(), vec![6, 94]);
    // A boundary past the last pane is no split.
    assert!(!tree.resize(1, 3, area));
}

/// A step (the grow and shrink keys: 3 cells, Resize panes' arrows: 2) and
/// the step back cancel out, and both move at any width: rounded down, a
/// grow and a shrink left the pane 1 % smaller each time, and above 200
/// columns the arrow to the right did nothing.
#[test]
fn a_step_back_undoes_a_step_at_every_width() {
    for w in [40, 86, 113, 160, 199, 201, 320, 700] {
        let area = Rect::new(0, 0, w, 30);
        for cells in [2, 3] {
            let mut tree = LayoutTree::flat(Orientation::Cols, &[50, 50], 2);
            assert!(tree.resize(0, cells, area));
            assert!(tree.root_shares()[0] > 50, "{cells} of {w}");
            assert!(tree.resize(0, -cells, area));
            assert!(
                tree.is_default(),
                "{cells} of {w}: {:?}",
                tree.root_shares()
            );
            assert!(tree.resize(0, -cells, area));
            assert!(tree.root_shares()[0] < 50, "{cells} of {w}");
        }
    }
}

/// A pane that keeps its columns ([`SplitNode::keep_cols`]) has them at every
/// share, a saved one too, which is not rewritten; a step starts at the sizes
/// on screen and stops there.
#[test]
fn kept_columns_hold_where_the_share_is_less() {
    let area = Rect::new(0, 0, 85, 30);
    let cols = |t: &LayoutTree, w| {
        let f = t.fit(Rect::new(0, 0, w, 30), Geometry::Flush);
        (f.rects[0].width, f.rects[1].width)
    };
    let mut tree = LayoutTree::new(Node::split(
        SplitNode::cols(vec![Node::pane(0), Node::pane(1)])
            .pct(&[60, 40])
            .keep_cols(1, 37),
    ));
    // 40 % of 85 is 34, of 120 it is 48.
    assert_eq!(cols(&tree, 85), (48, 37));
    assert_eq!(cols(&tree, 120), (72, 48));
    assert_eq!(tree.root_shares(), vec![60, 40]);
    // The other pane cannot grow, and nothing is stored for the try.
    assert!(tree.resize(0, 2, area));
    assert!(tree.is_default(), "{:?}", tree.root_shares());
    // A step the other way starts at 37, not at the share's 34.
    assert!(tree.resize(0, -4, area));
    assert!(
        (40..=42).contains(&cols(&tree, 85).1),
        "{:?}",
        cols(&tree, 85)
    );
    assert!(tree.resize(0, 40, area));
    assert_eq!(cols(&tree, 85), (48, 37));
    // A share saved on a wider screen counts again there.
    assert!(tree.set_root_shares(&[75, 25]));
    assert_eq!(cols(&tree, 85), (48, 37));
    assert_eq!(cols(&tree, 160), (120, 40));
    assert_eq!(tree.root_shares(), vec![75, 25]);
    // Stacked, or with no room for twice that, the shares alone count.
    let half = |t: &LayoutTree, r| t.fit(r, Geometry::Flush).rects[1];
    assert_eq!(half(&tree, Rect::new(0, 0, 70, 40)).height, 10);
    assert!(tree.turn(0));
    assert_eq!(half(&tree, Rect::new(0, 0, 85, 40)).height, 10);
}

#[test]
fn resize_pane_takes_the_trailing_boundary_or_the_leading_one_for_the_last() {
    let area = Rect::new(0, 0, 100, 30);
    let mut tree = LayoutTree::flat(Orientation::Cols, &[34, 33, 33], 3);
    assert!(tree.resize_pane(2, 10, area));
    assert_eq!(tree.root_shares(), vec![34, 23, 43]);
    assert!(tree.resize_pane(0, 10, area));
    assert_eq!(tree.root_shares(), vec![44, 13, 43]);
}

#[test]
fn reset_restores_the_pair_and_drops_the_override_at_the_default() {
    let area = Rect::new(0, 0, 100, 30);
    let mut tree = LayoutTree::flat(Orientation::Cols, &[70, 30], 2);
    tree.resize(0, -20, area);
    assert!(!tree.is_default());
    assert!(tree.reset(0));
    assert_eq!(tree.root_shares(), vec![70, 30]);
    assert!(tree.is_default(), "no stale override after a reset");
}

#[test]
fn turn_flips_the_configured_axis_and_back() {
    let mut tree = LayoutTree::flat(Orientation::Cols, &[50, 50], 2);
    assert!(tree.turn(0));
    assert_eq!(tree.root_turned(), Some(Orientation::Rows));
    assert!(tree.turn_root());
    assert_eq!(tree.root_turned(), Some(Orientation::Cols));
    // A one-pane tree has no split to turn.
    let mut one = LayoutTree::new(Node::pane(0));
    assert!(!one.turn_root());
    assert!(!one.turn_pane(0));
}

/// The Scanner arrangement: tasks │ issues over detail; the tasks share
/// follows the width until resized.
fn scanner() -> LayoutTree {
    fn tasks(area: Rect, axis: Orientation) -> Vec<Constraint> {
        let p = if axis == Orientation::Rows {
            40
        } else if area.width >= 120 {
            50
        } else {
            42
        };
        vec![Constraint::Percentage(p), Constraint::Percentage(100 - p)]
    }
    LayoutTree::new(Node::split(
        SplitNode::rows(vec![
            Node::split(SplitNode::cols(vec![Node::pane(0), Node::pane(1)]).fit(tasks)),
            Node::pane(2),
        ])
        .pct(&[60, 40]),
    ))
    .with_ids(&["tasks", "issues", "detail"])
    .with_legacy(LegacyForm::Firsts)
}

#[test]
fn nested_boundaries_number_in_pre_order() {
    let tree = scanner();
    let f = tree.fit(Rect::new(0, 0, 100, 30), Geometry::Flush);
    let b: Vec<usize> = f.gutters.iter().map(|g| g.boundary).collect();
    assert_eq!(b, vec![0, 1]);
    assert!(f.gutters[0].horizontal);
    assert!(!f.gutters[1].horizontal);
    // Narrow: the inner split stacks and its gutter turns horizontal.
    let f = tree.fit(Rect::new(0, 0, 60, 30), Geometry::Flush);
    assert!(f.gutters.iter().all(|g| g.horizontal));
    assert_eq!(tree.pane_boundary(2), Some((0, -1)));
    assert_eq!(tree.pane_boundary(1), Some((1, -1)));
    assert_eq!(tree.pane_boundary(0), Some((1, 1)));
    // The top row's own boundary runs along both its panes; the inner one
    // does not reach the detail.
    assert_eq!(tree.boundary_touches(0, 0), Some(true));
    assert_eq!(tree.boundary_touches(0, 2), Some(true));
    assert_eq!(tree.boundary_touches(1, 1), Some(true));
    assert_eq!(tree.boundary_touches(1, 2), Some(false));
    assert_eq!(tree.boundary_touches(7, 0), None, "no such boundary");
}

#[test]
fn content_fit_split_resizes_from_its_shares_on_screen() {
    let mut tree = scanner();
    let area = Rect::new(0, 0, 130, 30);
    // 50 % at ≥120 columns; a 13-cell drag is 10 %.
    assert!(tree.resize(1, 13, area));
    let f = tree.fit(area, Geometry::Flush);
    assert_eq!(f.rects[0].width, 78);
    // Reset follows the width again (no override kept).
    assert!(tree.reset(1));
    assert_eq!(tree.fit(area, Geometry::Flush).rects[0].width, 65);
}

#[test]
fn fixed_splits_record_no_gutter_and_take_no_resize() {
    let mut tree = LayoutTree::new(Node::split(
        SplitNode::rows(vec![
            Node::split(SplitNode::cols(vec![Node::pane(0), Node::pane(1)]).fixed()),
            Node::pane(2),
        ])
        .pct(&[50, 50]),
    ));
    let area = Rect::new(0, 0, 100, 30);
    let f = tree.fit(area, Geometry::Flush);
    assert_eq!(f.gutter_rects().len(), 1);
    assert!(!tree.resize(1, 5, area));
    assert!(!tree.turn(1));
    // A pane of the fixed split grows through the resizable root.
    assert_eq!(tree.pane_boundary(1), Some((0, 1)));
}

#[test]
fn decks_show_one_member_and_hide_the_rest() {
    let tree = LayoutTree::new(Node::split(
        SplitNode::cols(vec![Node::pane(0), Node::deck(vec![1, 2])]).pct(&[50, 50]),
    ));
    let f = tree.fit(Rect::new(0, 0, 100, 20), Geometry::Flush);
    assert_eq!(f.rects[1], Rect::new(50, 0, 50, 20));
    assert_eq!(f.rects[2].area(), 0);
}

#[test]
fn snapshot_restores_turns_and_shares() {
    let area = Rect::new(0, 0, 130, 30);
    let mut tree = scanner();
    let snap = tree.snapshot();
    tree.resize(0, 5, area);
    tree.turn(1);
    assert_ne!(tree.snapshot(), snap);
    tree.restore(&snap);
    assert!(tree.is_default());
    // A foreign snapshot never panics.
    tree.restore(&[9, 200, 1]);
    tree.restore(&[]);
}

#[test]
fn legacy_firsts_round_trip() {
    let area = Rect::new(0, 0, 130, 30);
    let mut tree = scanner();
    assert_eq!(tree.legacy_persist(), (None, None));
    tree.resize(0, 3, area);
    assert_eq!(tree.legacy_persist(), (None, Some(vec![70])));
    tree.resize(1, 13, area);
    assert_eq!(tree.legacy_persist(), (None, Some(vec![70, 60])));
    let mut back = scanner();
    back.legacy_apply(None, Some(&[70, 60]));
    assert_eq!(back.snapshot(), tree.snapshot());
    // An old one-number ratio sets the top only; 0 is untouched.
    let mut old = scanner();
    old.legacy_apply(None, Some(&[0, 55]));
    assert_eq!(old.legacy_persist(), (None, Some(vec![0, 55])));
}

#[test]
fn grammar_round_trips_and_applies() {
    let area = Rect::new(0, 0, 130, 30);
    let mut tree = scanner();
    assert_eq!(tree.to_grammar(), "rows(cols(tasks, issues), detail)");
    tree.resize(0, 3, area);
    tree.turn(1);
    let text = tree.to_grammar();
    assert_eq!(text, "rows(70:rows(tasks, issues), 30:detail)");
    let mut back = scanner();
    back.apply_grammar(&text).unwrap();
    assert_eq!(back, tree);
    // Default shares written by hand read as the default.
    let mut d = scanner();
    d.apply_grammar("rows(60:cols(tasks, issues), 40:detail)")
        .unwrap();
    assert!(d.is_default());
}

#[test]
fn grammar_refuses_whole_and_changes_nothing() {
    let mut tree = scanner();
    let cases = [
        (
            "rows(cols(tasks, issues), nope)",
            TreeError::UnknownPane("nope".into()),
        ),
        (
            "rows(cols(tasks, tasks), detail)",
            TreeError::Duplicate("tasks".into()),
        ),
        ("rows(50:cols(tasks, issues), detail)", TreeError::Shares),
        ("rows(50:cols(tasks, issues), 40:detail)", TreeError::Shares),
        ("rows(detail, cols(tasks, issues))", TreeError::Shape),
        ("cols(tasks, issues, detail)", TreeError::Shape),
    ];
    for (text, err) in cases {
        assert_eq!(tree.apply_grammar(text), Err(err), "{text}");
        assert!(tree.is_default(), "{text}");
    }
    assert!(matches!(parse("rows("), Err(TreeError::Syntax(_))));
    assert_eq!(parse(&"x".repeat(5000)), Err(TreeError::TooLong));
    let deep = format!("{}a, b{}", "rows(".repeat(8), ")".repeat(8));
    assert_eq!(parse(&deep), Err(TreeError::TooDeep));
    let many = format!(
        "cols({})",
        (0..13)
            .map(|i| format!("p{i}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    assert_eq!(parse(&many), Err(TreeError::TooManyLeaves));
}

#[test]
fn normalize_handles_degenerate_input() {
    assert_eq!(normalize_ratio(&[]), Vec::<u16>::new());
    assert_eq!(normalize_ratio(&[0, 0, 0]), vec![34, 33, 33]);
    assert_eq!(normalize_ratio(&[1, 1]), vec![50, 50]);
    assert_eq!(
        normalize_ratio(&[u16::MAX, u16::MAX, 1])
            .iter()
            .sum::<u16>(),
        100
    );
}

proptest! {
    #[test]
    fn hostile_trees_never_panic(text in "\\PC{0,200}") {
        let mut tree = scanner();
        let _ = tree.apply_grammar(&text);
    }

    #[test]
    fn grammar_like_trees_never_panic(text in "[a-z(),:;=0-9 ]{0,120}") {
        let _ = parse(&text);
    }

    #[test]
    fn resizes_keep_sums_minimums_and_every_pane(
        steps in proptest::collection::vec((0usize..3, -40i32..40), 0..20),
        w in 0u16..220, h in 0u16..70,
    ) {
        let area = Rect::new(0, 0, w, h);
        let mut tree = scanner();
        for (b, d) in steps {
            tree.resize(b, d, area);
            let f = tree.fit(area, Geometry::Drawn);
            prop_assert_eq!(f.rects.len(), 3);
            for s in &f.splits {
                let sum: u32 = s.children.iter().map(|r| u32::from(
                    if s.axis == Orientation::Cols { r.width } else { r.height })).sum();
                let span = if s.axis == Orientation::Cols { s.area.width } else { s.area.height };
                prop_assert_eq!(sum, u32::from(span));
            }
            if let Node::Split(root) = tree.root() {
                if let Some(sh) = root.shares() {
                    prop_assert_eq!(sh.iter().map(|x| u32::from(*x)).sum::<u32>(), 100);
                }
            }
        }
        let text = tree.to_grammar();
        let mut back = scanner();
        prop_assert!(back.apply_grammar(&text).is_ok());
        prop_assert_eq!(back.to_grammar(), text);
    }
}

/// The pre-PL1 Scanner `pane_rects` (the oracle for the migrated tree).
fn old_scanner(area: Rect, shell: Geometry) -> Vec<Rect> {
    let rows =
        Layout::vertical([Constraint::Percentage(60), Constraint::Percentage(40)]).split(area);
    let (top, detail) = (rows[0], rows[1]);
    let pct = if top.width < STACK_BELOW {
        40
    } else if top.width >= 120 {
        50
    } else {
        42
    };
    let c = [
        Constraint::Percentage(pct),
        Constraint::Percentage(100 - pct),
    ];
    let (a, b) = if top.width < STACK_BELOW {
        let p = Layout::vertical(c).split(top);
        (p[0], p[1])
    } else {
        let mut p: [Rect; 2] = Layout::horizontal(c).areas(top);
        shell.carve_cols(&mut p);
        (p[0], p[1])
    };
    vec![a, b, detail]
}

/// The pre-PL1 Canary `pane_rects` (the oracle for the migrated tree).
fn old_canary(area: Rect, shell: Geometry) -> Vec<Rect> {
    let rows =
        Layout::vertical([Constraint::Percentage(62), Constraint::Percentage(38)]).split(area);
    let (top, detail) = (rows[0], rows[1]);
    let (list, right) = if top.width < STACK_BELOW {
        let p = Layout::vertical([Constraint::Length(5), Constraint::Min(0)]).split(top);
        (p[0], p[1])
    } else {
        let mut p: [Rect; 2] =
            Layout::horizontal([Constraint::Length(30), Constraint::Min(0)]).areas(top);
        shell.carve_cols(&mut p);
        (p[0], p[1])
    };
    let r = Layout::vertical([Constraint::Length(4), Constraint::Min(0)]).split(right);
    vec![list, r[0], r[1], detail]
}

fn canary() -> LayoutTree {
    fn list(_: Rect, axis: Orientation) -> Vec<Constraint> {
        let first = if axis == Orientation::Rows { 5 } else { 30 };
        vec![Constraint::Length(first), Constraint::Min(0)]
    }
    fn forms(_: Rect, _: Orientation) -> Vec<Constraint> {
        vec![Constraint::Length(4), Constraint::Min(0)]
    }
    let right = SplitNode::rows(vec![Node::pane(1), Node::pane(2)])
        .fit(forms)
        .fixed();
    let top = SplitNode::cols(vec![Node::pane(0), Node::split(right)])
        .fit(list)
        .fixed();
    LayoutTree::new(Node::split(
        SplitNode::rows(vec![Node::split(top), Node::pane(3)]).pct(&[62, 38]),
    ))
}

#[test]
fn nested_trees_match_the_old_hand_layouts_at_every_size() {
    let (s, c) = (scanner(), canary());
    for shell in SHELLS {
        for w in [0u16, 40, 79, 80, 119, 120, 200] {
            for h in [0u16, 5, 16, 24, 60] {
                let area = Rect::new(1, 2, w, h);
                assert_eq!(
                    s.fit(area, shell).rects,
                    old_scanner(area, shell),
                    "{w}x{h}"
                );
                assert_eq!(c.fit(area, shell).rects, old_canary(area, shell), "{w}x{h}");
                // The fixed Canary splits record no gutter; its root does.
                assert!(c.fit(area, shell).gutters.iter().all(|g| g.boundary == 0));
            }
        }
    }
}

#[test]
fn a_turned_root_lays_its_children_side_by_side_from_80_columns() {
    let mut c = canary();
    assert!(c.turn(0));
    let f = c.fit(Rect::new(0, 0, 200, 40), Geometry::Drawn);
    // Detail beside the top row (62 % of 200), the lens `│` before it.
    assert_eq!(f.rects[3].x, 125);
    assert_eq!(f.rects[3].height, 40);
    assert!(!f.gutters.first().is_some_and(|g| g.horizontal));
    // A fixed inner split never turns.
    assert!(!c.turn(1));
    assert!(!c.turn(2));
}
