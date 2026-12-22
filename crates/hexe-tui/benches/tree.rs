//! Semantic tree build/diff benchmark (`docs/arch/semantic-tree.md` §10,
//! WP-T1): the per-frame cost budget (< 1 ms build at 200×60) checked
//! before the Recast pilot draws from the tree.
//!
//! - `busy`: a Traffic screen at 200×60 — stats bar, lens tabs, filter bar,
//!   a 10,000-row history table virtualised to its 55 visible rows of 9
//!   cells, request and response detail with 20 headers each, status line
//!   (about 800 nodes). `spec` is making the `NodeSpec`s (what a builder
//!   does from state), `build` is `TreeBuilder::build`, `diff` compares two
//!   consecutive frames (scrolled by one row, focus moved).
//! - `plugin` (ST6.5): a plugin view's `Rows` table at the caps, 5,000
//!   keyed rows of 16 cells (plugin text), each with an entity and two row
//!   actions, virtualised to its 55 visible rows, under the tab's chrome.
//! - `stress`: the same table not virtualised (10,000 rows, about 100,000
//!   nodes), for headroom only; no real screen does this.
//!
//! No harness dependency (as `hexe-core/benches/world.rs`): `Instant`, the
//! median of a few runs, microseconds on stdout. The binary crate has no
//! library target, so the module is included by path.
//!
//! ```text
//! cargo bench -p hexe-tui --bench tree -- [--runs N]
//! ```

#[path = "../src/tree/mod.rs"]
mod tree;

use std::hint::black_box;
use std::time::{Duration, Instant};

use hexe_core::history::HistoryId;
use hexe_core::tree::{
    ActionKind, ContextName, Count, NodeAction, NodeKey, NodeSpec, NodeState, Role, TreeText,
};
use tree::{diff, TreeBuilder};

/// Rows in the history.
const TOTAL_ROWS: u64 = 10_000;
/// Rows visible at 200×60.
const VISIBLE_ROWS: u64 = 55;
/// Columns of the history table.
const COLUMNS: [&str; 9] = [
    "#", "Host", "Method", "Path", "Status", "Length", "Type", "Time", "Notes",
];
/// Headers in each detail pane.
const HEADERS: usize = 20;
/// Default timed runs (the median is reported).
const DEFAULT_RUNS: usize = 21;

fn hexe(s: &'static str) -> TreeText {
    TreeText::hexe(s)
}

fn row(id: u64, focused: bool) -> NodeSpec {
    let mut r = NodeSpec::new(
        NodeKey::History(HistoryId(id as i64)),
        Role::Row,
        TreeText::hexe(format!("#{id}")),
    )
    .action(NodeAction::new("nav.confirm", "Open", ActionKind::Primary))
    .action(NodeAction::new(
        "proxy.send_to_recast",
        "Send to Recast",
        ActionKind::Secondary,
    ))
    .action(NodeAction::new(
        "graph.pivot",
        "Pivot",
        ActionKind::Navigation,
    ))
    .state(NodeState::FOCUSABLE);
    if focused {
        r = r.state(NodeState::FOCUSED | NodeState::SELECTED);
    }
    r.children = COLUMNS
        .iter()
        .enumerate()
        .map(|(i, c)| {
            NodeSpec::new(NodeKey::Ordinal(i as u32), Role::Cell, hexe(c))
                .value(TreeText::target(format!("app.example.test/{id}/{c}")))
        })
        .collect();
    r
}

fn headers(slot: &'static str) -> NodeSpec {
    let mut list = NodeSpec::new(NodeKey::slot(slot), Role::DescriptionList, hexe("Headers"));
    for i in 0..HEADERS {
        list.children.push(
            NodeSpec::new(NodeKey::Ordinal(i as u32), Role::Term, hexe("Header"))
                .value(TreeText::target(format!("X-Header-{i}")))
                .child(
                    NodeSpec::new(NodeKey::slot("value"), Role::Definition, hexe("Value"))
                        .value(TreeText::target("some header value that is long enough")),
                ),
        );
    }
    list
}

/// One Traffic frame: rows `first..first+shown` of `TOTAL_ROWS`, `focus`
/// focused.
fn frame(first: u64, shown: u64, focus: u64) -> NodeSpec {
    let mut stats = NodeSpec::new(
        NodeKey::slot("stats"),
        Role::Bar(hexe_core::tree::BarEdge::Top),
        hexe("Stats"),
    );
    for s in ["project", "proxy", "scope", "oast", "jobs", "clock"] {
        stats.children.push(
            NodeSpec::new(NodeKey::slot(s), Role::Label, hexe("chip"))
                .value(TreeText::hexe("value")),
        );
    }
    let mut tabs = NodeSpec::new(NodeKey::slot("lenses"), Role::TabList, hexe("Lenses"));
    for s in [
        "traffic", "target", "attack", "findings", "oracle", "jobs", "logger", "settings",
    ] {
        tabs.children.push(
            NodeSpec::new(NodeKey::slot(s), Role::Tab, hexe("lens")).action(NodeAction::new(
                "nav.confirm",
                "Open",
                ActionKind::Primary,
            )),
        );
    }
    let mut bar = NodeSpec::new(NodeKey::slot("filter"), Role::Toolbar, hexe("Filter"));
    for i in 0..10u32 {
        bar.children.push(
            NodeSpec::new(NodeKey::Ordinal(i), Role::Button, hexe("chip")).action(NodeAction::new(
                "filter.toggle",
                "Toggle",
                ActionKind::Secondary,
            )),
        );
    }
    let mut table = NodeSpec::new(NodeKey::slot("list"), Role::Table, hexe("HTTP history"))
        .context(ContextName::new("list"))
        .count(Count {
            total: TOTAL_ROWS,
            first_shown: first,
        });
    let mut head = NodeSpec::new(NodeKey::slot("head"), Role::Row, hexe("Columns"));
    for (i, c) in COLUMNS.iter().enumerate() {
        head.children.push(NodeSpec::new(
            NodeKey::Ordinal(i as u32),
            Role::ColumnHeader,
            hexe(c),
        ));
    }
    table.children.push(head);
    for id in first..first + shown {
        table.children.push(row(id, id == focus));
    }
    let detail = NodeSpec::new(NodeKey::slot("detail"), Role::Split, hexe("Detail"))
        .child(
            NodeSpec::new(
                NodeKey::slot("request"),
                Role::RequestView { editable: false },
                hexe("Request"),
            )
            .value(TreeText::target("GET /login HTTP/1.1 · 312 B"))
            .child(headers("headers")),
        )
        .child(NodeSpec::new(
            NodeKey::slot("divider"),
            Role::Splitter,
            hexe("Divider"),
        ))
        .child(
            NodeSpec::new(
                NodeKey::slot("response"),
                Role::ResponseView,
                hexe("Response"),
            )
            .value(TreeText::target("200 OK · 1.2 KiB · 84 ms"))
            .child(headers("headers")),
        );
    NodeSpec::new(NodeKey::slot("root"), Role::Window, hexe("HEXE"))
        .child(stats)
        .child(tabs)
        .child(
            NodeSpec::new(
                NodeKey::slot("traffic"),
                Role::Lens("traffic".into()),
                hexe("Traffic"),
            )
            .context(ContextName::new("proxy"))
            .child(bar)
            .child(table)
            .child(detail),
        )
        .child(NodeSpec::new(
            NodeKey::slot("status"),
            Role::Status,
            hexe("Status"),
        ))
}

/// Rows and columns of the plugin `Rows` table (the view caps).
const PLUGIN_ROWS: u64 = 5_000;
const PLUGIN_COLUMNS: usize = 16;

/// A plugin tab with a `Rows` table at the caps, rows `first..first+shown`
/// shown, `focus` selected.
fn plugin_frame(first: u64, shown: u64, focus: u64) -> NodeSpec {
    let p = |s: String| TreeText::plugin("bench.plugin", s);
    let mut header = NodeSpec::new(NodeKey::slot("header"), Role::Row, hexe("Header row"));
    for c in 0..PLUGIN_COLUMNS {
        header = header.child(NodeSpec::new(
            NodeKey::Ordinal(c as u32),
            Role::ColumnHeader,
            p(format!("Column {c}")),
        ));
    }
    let mut table = NodeSpec::new(NodeKey::slot("rows"), Role::Table, hexe("Rows"))
        .count(Count {
            total: PLUGIN_ROWS,
            first_shown: first,
        })
        .child(header);
    for id in first..(first + shown).min(PLUGIN_ROWS) {
        let host = format!("h{id}.example");
        let mut row = NodeSpec::new(
            NodeKey::plugin("bench.plugin", host.clone()),
            Role::Row,
            p(host.clone()),
        )
        .action(NodeAction::new(
            "nav.confirm",
            "Confirm",
            ActionKind::Primary,
        ))
        .action(NodeAction::new("scan", "Scan", ActionKind::Secondary))
        .action(NodeAction::new("forget", "Forget", ActionKind::Secondary))
        .action(NodeAction::new(
            "graph.pivot_open",
            "Pivot (next actions)",
            ActionKind::Navigation,
        ));
        if let Ok(e) = format!("host:{host}").parse() {
            row = row.entity(e);
        }
        if id == focus {
            row = row.state(NodeState::SELECTED | NodeState::FOCUSED);
        }
        for c in 0..PLUGIN_COLUMNS {
            row = row.child(
                NodeSpec::new(
                    NodeKey::Ordinal(c as u32),
                    Role::Cell,
                    p(format!("Column {c}")),
                )
                .value(p(format!("cell {id}.{c}"))),
            );
        }
        table = table.child(row);
    }
    let region = NodeSpec::new(NodeKey::Ordinal(0), Role::Region, p("Hosts".to_owned()))
        .context(ContextName::new("list"))
        .state(NodeState::FOCUSABLE)
        .child(table);
    NodeSpec::new(NodeKey::slot("root"), Role::Window, hexe("HEXE")).child(
        NodeSpec::new(
            NodeKey::plugin("bench.plugin", "hosts"),
            Role::Place("plugin".into()),
            p("Hosts seen".to_owned()),
        )
        .child(NodeSpec::new(
            NodeKey::slot("owner"),
            Role::Label,
            hexe("◇ plugin"),
        ))
        .child(NodeSpec::new(NodeKey::slot("panes"), Role::Split, hexe("Panes")).child(region)),
    )
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v.get(v.len() / 2).copied().unwrap_or_default()
}

fn us(d: Duration) -> String {
    format!("{:>10.1} µs", d.as_secs_f64() * 1e6)
}

fn case(name: &str, shown: u64, runs: usize) {
    case_of(name, shown, runs, frame);
}

fn case_of(name: &str, shown: u64, runs: usize, frame: fn(u64, u64, u64) -> NodeSpec) {
    let mut builder = TreeBuilder::new();
    let (mut spec_t, mut build_t, mut diff_t) = (Vec::new(), Vec::new(), Vec::new());
    let mut nodes = 0;
    let mut changed = 0;
    for r in 0..runs as u64 {
        let first = r % 100;
        let t = Instant::now();
        let a = black_box(frame(first, shown, first + 3));
        let b = black_box(frame(first + 1, shown, first + 4));
        spec_t.push(t.elapsed() / 2);

        let t = Instant::now();
        let ta = builder.build(a);
        build_t.push(t.elapsed());
        let tb = builder.build(b);
        nodes = ta.len();

        let t = Instant::now();
        let d = black_box(diff(&ta, &tb));
        diff_t.push(t.elapsed());
        changed = d.added.len() + d.removed.len() + d.changed.len() + d.children_changed.len();
    }
    println!(
        "{name:<8} {nodes:>7} nodes  spec {}  build {}  diff {}  ({changed} ids in diff)",
        us(median(spec_t)),
        us(median(build_t)),
        us(median(diff_t)),
    );
}

fn main() {
    let mut runs = DEFAULT_RUNS;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--runs" {
            runs = args
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(runs)
                .max(1);
        }
    }
    println!("semantic tree bench, median of {runs} runs");
    case("busy", VISIBLE_ROWS, runs);
    case_of("plugin", VISIBLE_ROWS, runs, plugin_frame);
    case("stress", TOTAL_ROWS, runs.min(5));
}
