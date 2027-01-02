//! The shared table's behaviour (P0.6).

use std::time::{Duration, Instant};

use super::*;

const COLUMNS: &[Column] = &[
    Column {
        key: "name",
        label: "Name",
        width: 10,
        align: Align::Left,
        grows: false,
        rank: None,
    },
    Column {
        key: "size",
        label: "Size",
        width: 8,
        align: Align::Right,
        grows: false,
        rank: Some(1),
    },
    Column {
        key: "time",
        label: "Time",
        width: 8,
        align: Align::Right,
        grows: false,
        rank: Some(0),
    },
    Column {
        key: "note",
        label: "Note",
        width: 20,
        align: Align::Left,
        grows: true,
        rank: None,
    },
];

/// Row `n` sorts by `(n * 7) % 10`.
fn by(_: usize, a: usize, b: usize) -> Ordering {
    ((a * 7) % 10).cmp(&((b * 7) % 10))
}

fn row(n: usize) -> Row {
    Row {
        key: NodeKey::Ordinal(u32::try_from(n).unwrap()),
        label: TreeText::hexe(format!("row {n}")),
        ticked: None,
        mark: None,
        cells: ["a", "b", "c", "d"]
            .map(|t| Cell::new(t, CellTone::Text))
            .to_vec(),
        actions: Vec::new(),
    }
}

fn keys(t: &TableState) -> Vec<usize> {
    t.order.clone()
}

#[test]
fn a_heading_sorts_and_again_reverses_and_pinned_rows_stay() {
    let mut t = TableState::default();
    t.arrange(5, 1, by);
    assert_eq!(keys(&t), [0, 1, 2, 3, 4]);
    t.select(3);
    assert!(t.command(TableCmd::SortBy(1), COLUMNS));
    t.arrange(5, 1, by);
    assert_eq!(keys(&t), [0, 3, 2, 1, 4]); // 7, 4, 1, 8 -> 1, 4, 7, 8
    assert_eq!(t.selected(), Some(3), "the selection stays on its row");
    assert_eq!(t.position(), Some(1));
    t.command(TableCmd::SortBy(1), COLUMNS);
    t.arrange(5, 1, by);
    assert_eq!(keys(&t), [0, 4, 1, 2, 3]);
    assert!(!t.command(TableCmd::SortBy(9), COLUMNS), "no such column");
}

#[test]
fn the_window_follows_the_selection_and_the_wheel_does_not_move_it() {
    let mut t = TableState::default();
    t.arrange(100, 0, by);
    t.laid_out(10);
    assert!(t.navigate(&Action::ScrollBottom));
    assert_eq!((t.selected(), t.window(10)), (Some(99), 90..100));
    t.scroll(-50);
    assert_eq!((t.selected(), t.window(10)), (Some(99), 40..50));
    assert!(t.navigate(&Action::ScrollUp));
    assert_eq!((t.selected(), t.window(10)), (Some(98), 89..99));
    t.scroll(i32::MAX);
    assert_eq!(t.window(10), 90..100);
    assert!(!t.navigate(&Action::Confirm));
}

#[test]
fn an_empty_table_takes_every_key() {
    let mut t = TableState::default();
    t.arrange(0, 1, by);
    assert_eq!(t.selected(), None);
    for a in [Action::ScrollDown, Action::ScrollBottom, Action::PageUp] {
        assert!(t.navigate(&a));
    }
    t.select_at(4);
    t.scroll(3);
    assert_eq!((t.selected(), t.window(10)), (None, 0..0));
}

#[test]
fn fewer_rows_keep_a_selection_in_them() {
    let mut t = TableState::default();
    t.arrange(9, 0, by);
    t.select(8);
    t.arrange(3, 0, by);
    assert_eq!(t.selected(), Some(2));
}

#[test]
fn columns_give_way_by_rank_and_the_last_takes_the_rest() {
    let mut t = TableState::default();
    let names = |t: &TableState, w: u16| -> Vec<(usize, u16)> { t.fit(COLUMNS, 2, w).shown };
    assert_eq!(names(&t, 60), [(0, 10), (1, 8), (2, 8), (3, 29)]);
    assert_eq!(names(&t, 45), [(0, 10), (1, 8), (3, 23)], "Time first");
    assert_eq!(names(&t, 35), [(0, 10), (3, 22)]);
    // Never the ones that cannot go, however narrow.
    assert_eq!(names(&t, 5), [(0, 10), (3, 1)]);
    t.command(TableCmd::Column(1), COLUMNS);
    t.command(TableCmd::Column(0), COLUMNS);
    assert_eq!(names(&t, 60), [(0, 10), (2, 8), (3, 38)]);
}

#[test]
fn widths_are_set_saved_and_reset() {
    let mut t = TableState::default();
    assert!(t.resize(COLUMNS, COLUMN_BOUNDARY, 5));
    assert!(!t.resize(COLUMNS, COLUMN_BOUNDARY + 3, 5), "it grows");
    assert!(!t.resize(COLUMNS, 0, 5), "a pane's edge");
    assert_eq!(t.to_text(COLUMNS).as_deref(), Some("name 15"));
    t.resize(COLUMNS, COLUMN_BOUNDARY, i32::MIN);
    assert_eq!(t.to_text(COLUMNS).as_deref(), Some("name 3"));
    let mut u = TableState::default();
    u.apply_text(COLUMNS, "name 15, nope 4, note 9, size x, time 9999");
    assert_eq!(u.to_text(COLUMNS).as_deref(), Some("name 15, time 200"));
    u.reset(COLUMNS, COLUMN_BOUNDARY);
    u.reset(COLUMNS, COLUMN_BOUNDARY + 2);
    assert_eq!(u.to_text(COLUMNS), None);
}

#[test]
fn a_hundred_thousand_rows_cost_what_the_window_costs() {
    let mut t = TableState::default();
    t.command(TableCmd::SortBy(0), COLUMNS);
    t.arrange(100_000, 0, by);
    t.navigate(&Action::ScrollBottom);
    let id = NodeId::root(&NodeKey::slot("t"));
    let (asked, start) = (std::cell::Cell::new(0), Instant::now());
    let node = t.node(
        id,
        NodeKey::slot("t"),
        "Rows",
        COLUMNS,
        None,
        40,
        true,
        |n| {
            asked.set(asked.get() + 1);
            row(n)
        },
        &mut Vec::new(),
    );
    assert_eq!(asked.get(), 40);
    assert_eq!(node.children.len(), 41, "the header and the window");
    assert_eq!(node.count.map(|c| c.total), Some(100_000));
    assert!(start.elapsed() < Duration::from_millis(500));
}
