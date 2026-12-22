//! Tests of the `Table` role renderer.

use hexe_core::history::HistoryId;
use hexe_core::tree::{ActionKind, ActionName, Count, NodeAction, NodeSpec, Role, TreeText};
use ratatui::backend::TestBackend;
use ratatui::Terminal;

use super::*;
use crate::action::Action;
use crate::tools::proxy::actions::{HistoryAction, HistoryColumn};
use crate::tree::TreeBuilder;

const TOOL: TabId = TabId(3);

fn cell(label: &'static str, text: &str) -> NodeSpec {
    NodeSpec::new(NodeKey::slot(label), Role::Cell, TreeText::hexe(label))
        .value(TreeText::target(text))
}

/// `#`, `Method`, a hidden `Host` and `Path`; `#` sorted descending and
/// sortable; rows 7 and 8 of 40 shown from row 10, 8 selected.
fn spec(table_state: NodeState) -> (NodeSpec, NodeId) {
    let table_key = NodeKey::slot("table");
    let table_id = NodeId::root(&table_key);
    let header_id = table_id.child(&header_key());
    let id_head = header_id.child(&NodeKey::slot("id"));
    let header = NodeSpec::new(header_key(), Role::Row, TreeText::hexe("Columns"))
        .child(
            NodeSpec::new(NodeKey::slot("id"), Role::ColumnHeader, TreeText::hexe("#"))
                .value(TreeText::hexe(SORT_DESC))
                .action(NodeAction::new(
                    "history.sort.id",
                    "Sort by #",
                    ActionKind::Primary,
                )),
        )
        .child(NodeSpec::new(
            NodeKey::slot("method"),
            Role::ColumnHeader,
            TreeText::hexe("Method"),
        ))
        .child(
            NodeSpec::new(
                NodeKey::slot("host"),
                Role::ColumnHeader,
                TreeText::hexe("Host"),
            )
            .state(NodeState::HIDDEN),
        )
        .child(NodeSpec::new(
            NodeKey::slot("path"),
            Role::ColumnHeader,
            TreeText::hexe("Path"),
        ));
    let row = |id: i64, method: &str, path: &str, state: NodeState| {
        NodeSpec::new(
            NodeKey::History(HistoryId(id)),
            Role::Row,
            TreeText::hexe(format!("#{id}")),
        )
        .state(state)
        .child(cell("id", &id.to_string()))
        .child(cell("method", method))
        .child(cell("host", "app.example.test"))
        .child(cell("path", path))
    };
    let spec = NodeSpec::new(table_key, Role::Table, TreeText::hexe("History"))
        .state(table_state)
        .count(Count {
            total: 40,
            first_shown: 10,
        })
        .child(header)
        .child(row(7, "GET", "/a?q=1", NodeState::EMPTY))
        .child(row(8, "POST", "/cart", NodeState::SELECTED))
        .child(NodeSpec::new(
            NodeKey::Ordinal(12),
            Role::Row,
            TreeText::hexe("loading"),
        ));
    (spec, id_head)
}

fn look() -> Look {
    Look {
        lead: 2,
        columns: vec![
            ColumnLook {
                width: 3,
                align: Align::Right,
                heading: None,
                tone: Tone::Muted,
            },
            ColumnLook {
                width: 6,
                align: Align::Left,
                heading: None,
                tone: Tone::Strong,
            },
            ColumnLook {
                width: 10,
                align: Align::Left,
                heading: None,
                tone: Tone::Path,
            },
        ],
        owner: Some((TOOL, 0)),
        anchors: true,
        ..Look::default()
    }
}

fn draw_table(look: &Look, state: NodeState, h: u16) -> (Vec<String>, HitMap, NodeId) {
    let (spec, id_head) = spec(state);
    let tree = TreeBuilder::new().build(spec);
    let Some(table) = tree.root() else {
        panic!("no root");
    };
    let resolve = vec![(
        id_head,
        ActionName::new("history.sort.id"),
        Action::History(HistoryAction::SortBy(HistoryColumn::Id)),
    )];
    let theme = Theme::default();
    let mut hits = HitMap::default();
    let mut term = Terminal::new(TestBackend::new(30, h)).unwrap_or_else(|_| unreachable!());
    let _ = term.draw(|f| {
        let _ = draw(
            &tree,
            table,
            look,
            &Actions(&resolve),
            Rect::new(0, 0, 30, h),
            f,
            &mut hits,
            &theme,
        );
    });
    let buf = term.backend().buffer().clone();
    let lines = (0..h)
        .map(|y| {
            (0..30u16)
                .map(|x| buf.cell((x, y)).map_or(" ", |c| c.symbol()))
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect();
    (lines, hits, table.id)
}

/// Headings (the sorted one with its arrow, a right-aligned one reaching
/// left), rows in their columns, a hidden column not drawn, a row not
/// loaded yet as `…`, the selection's cue.
#[test]
fn the_table_draws_its_visible_columns_and_rows() {
    let (lines, _, _) = draw_table(&look(), NodeState::FOCUSED, 5);
    assert_eq!(lines[0], "   #▼ Method Path");
    assert_eq!(lines[1], "    7 GET    /a?q=1");
    assert_eq!(lines[2], "▸   8 POST   /cart");
    assert_eq!(lines[3], "  …");
    assert!(
        !lines.iter().any(|l| l.contains("app.example")),
        "{lines:?}"
    );
}

/// A sortable heading's spot runs its sort through the node's gesture; a
/// heading with no action is inert; rows reach the lens's own row gesture
/// at their index in the whole list and are in the layout map.
#[test]
fn headings_sort_and_rows_keep_their_index() {
    let (_, hits, table) = draw_table(&look(), NodeState::FOCUSED, 5);
    assert_eq!(
        hits.hit(2, 0),
        Some(&HitTarget::Button(Box::new(Action::History(
            HistoryAction::SortBy(HistoryColumn::Id)
        ))))
    );
    assert!(
        !matches!(hits.hit(8, 0), Some(HitTarget::Button(_))),
        "Method has no sort action"
    );
    assert_eq!(
        hits.hit(10, 2),
        Some(&HitTarget::Row {
            tool: TOOL,
            pane: 0,
            row: 11
        })
    );
    assert!(hits
        .layout()
        .iter()
        .any(|(_, id, p)| *id == table && *p == Part::Body));
    let rows = hits
        .layout()
        .iter()
        .filter(|(r, _, p)| *p == Part::Body && r.height == 1)
        .count();
    assert_eq!(rows, 3, "every shown row is its node in the layout map");
}

/// The empty lines replace the rows, the header stays.
#[test]
fn empty_lines_replace_the_rows() {
    let mut l = look();
    l.empty = Some(vec!["No matching items".into(), "clear filters".into()]);
    let (lines, hits, _) = draw_table(&l, NodeState::EMPTY, 6);
    assert_eq!(lines[0], "   #▼ Method Path");
    assert!(
        lines.iter().any(|x| x.contains("No matching items")),
        "{lines:?}"
    );
    assert!(!lines.iter().any(|x| x.contains("POST")), "{lines:?}");
    assert!(!matches!(hits.hit(10, 2), Some(HitTarget::Row { .. })));
}

/// Too small to draw: nothing, no body.
#[test]
fn a_tiny_rect_draws_nothing() {
    let (lines, hits, _) = draw_table(&look(), NodeState::EMPTY, 1);
    assert_eq!(lines, vec![String::new()]);
    assert!(hits.layout().is_empty());
}

/// Focus is the table's or one of its rows'.
#[test]
fn focus_is_the_tables_or_a_rows() {
    let (spec, _) = spec(NodeState::EMPTY);
    let tree = TreeBuilder::new().build(spec);
    let Some(table) = tree.root() else {
        panic!("no root");
    };
    assert!(!focused(&tree, table));
    assert_eq!(rows(&tree, table).count(), 3);
    assert!(header(&tree, table).is_some());
}

/// Lane B's requests (ST5): a glyph and its word split after the padding,
/// a muted tail from its separator.
#[test]
fn composite_cells_split_where_they_say() {
    assert_eq!(
        super::split_at_char("  ● running", ' '),
        ("  ●", " running")
    );
    assert_eq!(super::split_at_char("done", ' '), ("done", ""));
}

/// Roles-tables (docs/design/roles/tables.md §2.1): the shared sort state
/// machine — a press on the sorted column reverses, a new column starts
/// ascending.
#[test]
fn sort_state_mechanics() {
    let mut s = SortState {
        column: HistoryColumn::Id,
        dir: SortDir::Asc,
    };
    s.sort_by(HistoryColumn::Id);
    assert_eq!(s.dir, SortDir::Desc, "the same column reverses");
    s.sort_by(HistoryColumn::Id);
    assert_eq!(s.dir, SortDir::Asc, "and back");
    s.sort_by(HistoryColumn::Status);
    s.sort_by(HistoryColumn::Url);
    assert_eq!(
        (s.column, s.dir),
        (HistoryColumn::Url, SortDir::Asc),
        "a new column starts ascending"
    );
}

/// Roles-tables: the shared header builder emits one ColumnHeader per
/// column, the sorted one with its direction value and SELECTED, each
/// sortable one offering its action as Primary (agent exposure as asked),
/// the shed one HIDDEN, and pushes every resolve entry under the header's
/// node id.
#[test]
fn sort_header_emits_columns_actions_and_resolve() {
    let table_id = NodeId::root(&NodeKey::slot("table"));
    let header_id = table_id.child(&header_key());
    let sort_id = Action::History(HistoryAction::SortBy(HistoryColumn::Id));
    let status_id = Action::History(HistoryAction::SortBy(HistoryColumn::Status));
    let columns = [
        HeaderColumn {
            key: NodeKey::slot("id"),
            label: "#",
            action: Some(sort_id.clone()),
            sort: Some(SortDir::Desc),
            hidden: false,
        },
        HeaderColumn {
            key: NodeKey::slot("status"),
            label: "Status",
            action: Some(status_id.clone()),
            sort: None,
            hidden: false,
        },
        HeaderColumn {
            key: NodeKey::slot("host"),
            label: "Host",
            action: None,
            sort: None,
            hidden: true,
        },
    ];
    let mut resolve = Vec::new();
    let header = sort_header(header_id, &columns, &mut resolve, AgentExposure::Read);
    assert_eq!(header.key, header_key());
    assert_eq!(header.role, Role::Row);
    assert_eq!(header.children.len(), 3);

    let id_head = &header.children[0];
    assert_eq!(id_head.role, Role::ColumnHeader);
    assert_eq!(
        id_head.value.as_ref().map(|v| v.text.as_str()),
        Some(SORT_DESC)
    );
    assert!(id_head.state.contains(NodeState::SELECTED));
    assert_eq!(id_head.actions.len(), 1);
    assert_eq!(id_head.actions[0].kind, ActionKind::Primary);
    assert_eq!(id_head.actions[0].agent, AgentExposure::Read);
    assert_eq!(id_head.actions[0].name.as_str(), "history.sort.id");

    let status_head = &header.children[1];
    assert_eq!(status_head.value, None);
    assert!(!status_head.state.contains(NodeState::SELECTED));
    assert_eq!(status_head.actions.len(), 1);

    let host_head = &header.children[2];
    assert!(host_head.actions.is_empty(), "display only");
    assert!(host_head.state.contains(NodeState::HIDDEN));

    assert_eq!(resolve.len(), 2);
    assert_eq!(
        resolve[0],
        (
            header_id.child(&NodeKey::slot("id")),
            ActionName::new("history.sort.id"),
            sort_id
        )
    );
    assert_eq!(resolve[1].0, header_id.child(&NodeKey::slot("status")));
}
