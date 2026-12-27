//! The Jobs lens's Scans view (the Scanner) as a semantic tree (ST5,
//! `docs/arch/semantic-tree.md` §16 WP-T5, schema in
//! `docs/ux/scanner-issues.md` "Tree schema"): a pure function of the
//! Scanner's state. Under the window root sits `Lens(jobs)` (the same
//! lens node the Tools view hangs under) and under it the Scans view's
//! `TabPanel`: the tasks pane (a `Table` of task rows), the Issues pane
//! (a `List` of rows and an expanded row's occurrences, plus the buttons
//! its lines carry), the detail pane (the exchange viewer or the Ran /
//! Seen / reason card, the pair or step strip) and, while open, the Rerun
//! with changes… form.
//!
//! The same builder makes the dispatcher's tree ([`lens_tree`]: rows
//! around the selection) and the frame's ([`build`] with the windows the
//! frame draws), so the drawing reads its pane titles from the nodes and
//! places each click region as its node with the press it always had.
//!
//! **Chain.** The `scanner` context sits on each pane's region (not on the
//! panel), so the focus path's chain is the pane chain exactly (pinned in
//! the tests): the lists `list` → `scanner`, the viewer `editor` →
//! `scanner`, the open form `text_input` alone.
//!
//! **Keys.** A task row is `task-<number>` (`scan-<request id>` for a scan
//! refused before it was recorded); an issue row `issue-<hash>` of its
//! book key (check, where it ran, variant: the key holds target text, so
//! only a hash of it is the node key), an occurrence
//! `issue-<hash>-<occurrence id>`.
//!
//! **Origins (§12).** Where an issue was seen (host, path) and a passive
//! issue's title (it may hold a parameter's name or a host) are the
//! target's (`Origin::Target`); check names, payloads and states are
//! HEXE's or the user's checks'. Nothing here is offered to agents: every
//! action is `Never` (scans send traffic; the rest changes what runs).

use std::borrow::Cow;

use hexe_core::tree::{
    ActionKind, ActionName, ContextName, Count, NodeAction, NodeId, NodeKey, NodeSpec, NodeState,
    Role, TreeText,
};

use super::form::{calibrate_text, on_off, Field, RerunForm};
use super::render::{self, DetailCard};
use super::rows::{Line, Row, RowKey};
use super::{ScanTask, Scanner, ScannerCmd, DETAIL, ISSUES, TASKS};
use crate::action::Action;
use crate::keymap::Context;
use crate::tools::ToolView as _;

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn owned(s: String) -> NodeKey {
    NodeKey::Slot(Cow::Owned(s))
}

fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

/// The rows a frame shows: `(first, how many)` of the tasks and of the
/// Issues lines; the Issues pane's width (its title names the selected
/// check only when it fits; `None`: whenever there is one).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Windows {
    pub tasks: (usize, usize),
    pub issues: (usize, usize),
    pub issues_width: Option<u16>,
}

/// Node ids the drawing places.
pub(super) struct Ids;

impl Ids {
    /// `TabPanel "Scans"`.
    pub fn panel() -> NodeId {
        NodeId::root(&crate::dispatch::root_key())
            .child(&slot("jobs"))
            .child(&slot("scans"))
    }
    /// Pane `pane`'s region.
    pub fn pane(pane: usize) -> NodeId {
        Self::panel().child(&slot(match pane {
            TASKS => "tasks",
            ISSUES => "issues",
            _ => "detail",
        }))
    }
    /// The detail pane's exchange viewer.
    pub fn viewer() -> NodeId {
        Self::pane(DETAIL).child(&slot("viewer"))
    }
    /// The task row keyed `key`.
    pub fn task(key: NodeKey) -> NodeId {
        Self::pane(TASKS).child(&slot("table")).child(&key)
    }
    /// The Issues line keyed `key`.
    pub fn line(key: &NodeKey) -> NodeId {
        Self::pane(ISSUES).child(&slot("list")).child(key)
    }
    /// The expand / collapse button of the line keyed `key`.
    pub fn toggle(key: &NodeKey) -> NodeId {
        Self::line(key).child(&slot("toggle"))
    }
    /// The sweep's `[ Stop ]`.
    pub fn sweep_stop() -> NodeId {
        Self::pane(ISSUES).child(&slot("sweep-stop"))
    }
    /// `{scanner.source_all} shows all N`.
    pub fn show_all() -> NodeId {
        Self::pane(ISSUES).child(&slot("show-all"))
    }
    /// The line that opens a reloaded task's rows in Traffic.
    pub fn open_traffic() -> NodeId {
        Self::pane(ISSUES).child(&slot("open-traffic"))
    }
    /// Strip stop `i`.
    pub fn stop(i: usize) -> NodeId {
        Self::pane(DETAIL).child(&slot("strip")).child(&stop_key(i))
    }
    /// The strip's diff / response switch.
    pub fn diff() -> NodeId {
        Self::pane(DETAIL)
            .child(&slot("strip"))
            .child(&slot("diff"))
    }
    /// The rerun form.
    pub fn form() -> NodeId {
        Self::panel().child(&slot("form"))
    }
    /// The form's field `f`.
    pub fn field(f: Field) -> NodeId {
        Self::form().child(&field_key(f))
    }
    /// The form's button `k` (Run, Run as it was, Cancel).
    pub fn form_button(k: usize) -> NodeId {
        Self::form().child(&field_key(match k {
            0 => Field::Run,
            1 => Field::RunAsWas,
            _ => Field::Cancel,
        }))
    }
    /// Row `i` of the form's open dropdown.
    pub fn pick(i: usize) -> NodeId {
        Self::form().child(&slot("choices")).child(&ordinal(i))
    }
}

fn ordinal(i: usize) -> NodeKey {
    NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX))
}

fn stop_key(i: usize) -> NodeKey {
    owned(format!("stop-{}", i + 1))
}

fn field_key(f: Field) -> NodeKey {
    slot(match f {
        Field::Check => "check",
        Field::Point => "point",
        Field::Recipe => "recipe",
        Field::MaxRequests => "max-requests",
        Field::Delay => "delay",
        Field::Jitter => "jitter",
        Field::Calibrate => "calibrate",
        Field::SharedCookies => "shared-cookies",
        Field::Target => "target",
        Field::Params => "parameters",
        Field::Run => "run",
        Field::RunAsWas => "run-as-was",
        Field::Cancel => "cancel",
    })
}

/// A task row's key.
pub(super) fn task_key(task: &ScanTask) -> NodeKey {
    match task.number() {
        Some(n) => owned(format!("task-{n}")),
        None => owned(format!("scan-{}", task.id)),
    }
}

/// FNV-1a over `bytes` (a stable short name for a key holding target
/// text).
fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn row_hash(key: &RowKey) -> String {
    let text = match key {
        RowKey::Active { check, at, n } => format!("a\u{0}{check}\u{0}{at}\u{0}{n}"),
        RowKey::Passive { check, origin, key } => format!("p\u{0}{check}\u{0}{origin}\u{0}{key}"),
    };
    format!("{:016x}", fnv(text.as_bytes()))
}

/// The key of Issues line `line` over `rows`.
pub(super) fn line_key(tool: &Scanner, rows: &[Row], line: Line) -> NodeKey {
    match line {
        Line::Row(r) => rows.get(r).map_or_else(
            || ordinal(r),
            |row| owned(format!("issue-{}", row_hash(&row.key))),
        ),
        Line::Occurrence(r, m) => rows.get(r).map_or_else(
            || ordinal(r),
            |row| {
                let id = row
                    .members
                    .get(m)
                    .and_then(|i| tool.issues.get(*i))
                    .map_or(0, |o| o.id);
                owned(format!("issue-{}-{id}", row_hash(&row.key)))
            },
        ),
    }
}

/// The tree and its resolve table.
pub(super) struct Built {
    /// `Lens(jobs)` with the Scans panel.
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it resolves to.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

/// The node action for `action` on node `id`, recorded in `resolve`.
fn act(
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    id: NodeId,
    action: Action,
    kind: ActionKind,
) -> NodeAction {
    let name = action.id();
    let a =
        NodeAction::new(name, action.title(), kind).agent(crate::shell::tree::exposure(&action));
    resolve.push((id, ActionName::new(name), action));
    a
}

fn button(
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    key: NodeKey,
    id: NodeId,
    label: &str,
    cmd: ScannerCmd,
) -> NodeSpec {
    NodeSpec::new(key, Role::Button, TreeText::hexe(label.to_owned())).action(act(
        resolve,
        id,
        Action::Scanner(cmd),
        ActionKind::Primary,
    ))
}

/// The tasks table's columns: key, heading.
const TASK_COLUMNS: [(&str, &str); 6] = [
    ("number", "#"),
    ("check", "Check"),
    ("point", "Point"),
    ("requests", "Requests"),
    ("issues", "Issues"),
    ("state", "State"),
];

/// Builds the Scans view. `show_focus`: mark the focused pane's node
/// `FOCUSED` (the dispatcher always does; an overlay hides the mark only).
pub(super) fn build(tool: &Scanner, w: &Windows, show_focus: bool) -> Built {
    let mut resolve = Vec::new();
    let modal = tool.form.is_some();
    let focus = tool.panes().focus();
    let on = |pane: usize| show_focus && !modal && focus == pane;
    let pane_state = |pane: usize| {
        if on(pane) {
            NodeState::FOCUSABLE | NodeState::FOCUSED
        } else {
            NodeState::FOCUSABLE
        }
    };
    let region = |pane: usize, label: &'static str, title: TreeText| {
        let mut r = NodeSpec::new(
            slot(match pane {
                TASKS => "tasks",
                ISSUES => "issues",
                _ => "detail",
            }),
            Role::Region,
            TreeText::hexe(label),
        )
        .context(ctx(Context::Scanner));
        if title.text != label {
            r = r.value(title);
        }
        r
    };

    // The tasks pane.
    let mut tasks = region(
        TASKS,
        "Scan tasks",
        TreeText::hexe(render::tasks_title(tool)),
    );
    {
        let mut header = NodeSpec::new(
            crate::ui::roles::table::header_key(),
            Role::Row,
            TreeText::hexe("Columns"),
        );
        for (key, label) in TASK_COLUMNS {
            header = header.child(NodeSpec::new(
                slot(key),
                Role::ColumnHeader,
                TreeText::hexe(label),
            ));
        }
        let mut table = NodeSpec::new(slot("table"), Role::Table, TreeText::hexe("Task list"))
            .context(ctx(Context::List))
            .count(Count {
                total: tool.tasks().len() as u64,
                first_shown: w.tasks.0 as u64,
            })
            .child(header);
        let mut row_focused = false;
        for (i, task) in tool
            .tasks()
            .iter()
            .enumerate()
            .skip(w.tasks.0)
            .take(w.tasks.1)
        {
            let (n, worst) = tool.issue_summary(task);
            let issues = match (n, worst) {
                (n, Some(s)) if n > 0 => format!("{n} {}", super::sev_upper(s)),
                (n, _) => n.to_string(),
            };
            let values = [
                task.number().map_or_else(String::new, |n| format!("#{n}")),
                task.name.clone(),
                task.point_text(),
                task.requests_text(),
                issues,
                task.state.word().to_owned(),
            ];
            let mut row =
                NodeSpec::new(task_key(task), Role::Row, TreeText::hexe(task.name.clone()));
            let mut state = NodeState::EMPTY;
            if i == tool.sel_task() {
                state |= NodeState::SELECTED;
                if on(TASKS) {
                    state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                    row_focused = true;
                }
            }
            row = row.state(state);
            for ((key, label), value) in TASK_COLUMNS.into_iter().zip(values) {
                row = row.child(
                    NodeSpec::new(slot(key), Role::Cell, TreeText::hexe(label))
                        .value(TreeText::hexe(value)),
                );
            }
            table = table.child(row);
        }
        let mut state = NodeState::FOCUSABLE;
        if on(TASKS) && !row_focused {
            state |= NodeState::FOCUSED;
        }
        tasks = tasks.state(NodeState::FOCUSABLE).child(table.state(state));
    }

    // The Issues pane.
    let mut issues = region(ISSUES, "Issues", render::issues_title(tool, w.issues_width));
    let empty_list = |total: u64| {
        NodeSpec::new(slot("list"), Role::List, TreeText::hexe("Issue list"))
            .context(ctx(Context::List))
            .count(Count {
                total,
                first_shown: 0,
            })
            .state(pane_state(ISSUES))
    };
    if let Some(_n) = render::unlisted_case(tool) {
        issues = issues
            .state(NodeState::FOCUSABLE)
            .child(empty_list(0))
            .child(button(
                &mut resolve,
                slot("open-traffic"),
                Ids::open_traffic(),
                "Open them in Traffic",
                ScannerCmd::OpenTraffic,
            ));
    } else {
        if tool.sweep().is_some() {
            issues = issues.child(button(
                &mut resolve,
                slot("sweep-stop"),
                Ids::sweep_stop(),
                "Stop",
                ScannerCmd::PassiveSweepCancel,
            ));
        }
        let rows = tool.rows();
        let lines = tool.lines_of(&rows);
        if lines.is_empty() {
            if !tool.all_rows().is_empty() {
                issues = issues.child(button(
                    &mut resolve,
                    slot("show-all"),
                    Ids::show_all(),
                    "Show all sources",
                    ScannerCmd::SourceAll,
                ));
            }
            issues = issues.state(NodeState::FOCUSABLE).child(empty_list(0));
        } else {
            let mut list = NodeSpec::new(slot("list"), Role::List, TreeText::hexe("Issue list"))
                .context(ctx(Context::List))
                .count(Count {
                    total: lines.len() as u64,
                    first_shown: w.issues.0 as u64,
                });
            let sel = tool.sel_issue();
            let mut row_focused = false;
            for (i, line) in lines.iter().enumerate().skip(w.issues.0).take(w.issues.1) {
                let key = line_key(tool, &rows, *line);
                let mut item = issue_item(tool, &rows, *line, key.clone());
                let mut state = NodeState::EMPTY;
                if i == sel {
                    state |= NodeState::SELECTED;
                    if on(ISSUES) {
                        state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                        row_focused = true;
                    }
                    if let Line::Row(r) = line {
                        if let Some(row) = rows.get(*r) {
                            let expanded = tool.is_expanded(&row.key);
                            state |= if expanded {
                                NodeState::EXPANDED
                            } else {
                                NodeState::COLLAPSED
                            };
                            let (label, cmd) = if expanded {
                                ("Collapse", ScannerCmd::IssueCollapse)
                            } else {
                                ("Expand", ScannerCmd::IssueExpand)
                            };
                            item = item.child(button(
                                &mut resolve,
                                slot("toggle"),
                                Ids::toggle(&key),
                                label,
                                cmd,
                            ));
                        }
                    }
                }
                list = list.child(item.state(state));
            }
            let mut state = NodeState::FOCUSABLE;
            if on(ISSUES) && !row_focused {
                state |= NodeState::FOCUSED;
            }
            issues = issues.state(NodeState::FOCUSABLE).child(list.state(state));
        }
        let unlisted = tool.selected_task().map_or(0, |t| tool.unlisted_issues(t));
        if unlisted > 0 && !lines.is_empty() {
            issues = issues.child(button(
                &mut resolve,
                slot("open-traffic"),
                Ids::open_traffic(),
                "Open them in Traffic",
                ScannerCmd::OpenTraffic,
            ));
        }
    }

    // The detail pane.
    let card = render::detail_card(tool);
    let mut detail = region(
        DETAIL,
        "Issue detail",
        TreeText::hexe(render::detail_title(tool, &card)),
    );
    let (key, label, value) = match &card {
        DetailCard::Evidence => ("viewer", "Exchange", None),
        DetailCard::Ran(_) => ("ran", "Ran", None),
        DetailCard::Seen(_) => ("seen", "Seen", None),
        DetailCard::Reason(kind, reason) => ("reason", *kind, Some(reason.clone())),
        DetailCard::Placeholder => ("empty", "No issue selected", None),
    };
    // The pane's context is the viewer's (`editor`) whatever it shows.
    let mut doc = NodeSpec::new(slot(key), Role::Document, TreeText::hexe(label))
        .context(ctx(Context::Editor))
        .state(pane_state(DETAIL) | NodeState::READ_ONLY);
    if let Some(v) = value {
        doc = doc.value(TreeText::hexe(v));
    }
    let diffing = tool.strip().is_some_and(|s| s.diff.is_some());
    if matches!(card, DetailCard::Evidence) && tool.evidence().record().is_some() && !diffing {
        // The loaded exchange: the message role's node (its summary, the
        // view switch, the exchange verbs).
        doc = crate::ui::roles::message::spec(
            tool.evidence().pane(),
            slot(key),
            label,
            Ids::viewer(),
            on(DETAIL),
            &tool.shown_exchange(),
            &mut resolve,
        );
    }
    detail = detail.state(NodeState::FOCUSABLE).child(doc);
    if let (Some(s), DetailCard::Evidence) = (tool.strip(), &card) {
        let mut strip = NodeSpec::new(slot("strip"), Role::TabList, TreeText::hexe("Stops"));
        for (i, st) in s.stops.iter().enumerate() {
            let mut tab = NodeSpec::new(stop_key(i), Role::Tab, TreeText::hexe(st.label.clone()))
                .value(TreeText::hexe(format!("#{}", st.txn)))
                .action(act(
                    &mut resolve,
                    Ids::stop(i),
                    Action::Scanner(ScannerCmd::StripStop(u8::try_from(i).unwrap_or(u8::MAX))),
                    ActionKind::Primary,
                ));
            if i == s.at {
                tab = tab.state(NodeState::SELECTED);
            }
            strip = strip.child(tab);
        }
        if s.is_pair() {
            let label = if s.diff.is_some() { "response" } else { "diff" };
            strip = strip.child(button(
                &mut resolve,
                slot("diff"),
                Ids::diff(),
                label,
                ScannerCmd::EvidenceDiff,
            ));
        }
        detail = detail.child(strip);
    }

    let mut panel = NodeSpec::new(slot("scans"), Role::TabPanel, TreeText::hexe("Scans"))
        .child(tasks)
        .child(issues)
        .child(detail);
    if let Some(f) = &tool.form {
        panel = panel.child(form(f, show_focus, &mut resolve));
    }
    let lens = NodeSpec::new(
        slot("jobs"),
        Role::Lens(Cow::Borrowed("jobs")),
        TreeText::hexe("Jobs"),
    )
    .value(TreeText::hexe("scans"))
    .child(panel);
    Built {
        spec: lens,
        resolve,
    }
}

/// One Issues line as a list item: a row (check, severity, confidence,
/// count, source; where it ran is the target's) or an occurrence.
fn issue_item(tool: &Scanner, rows: &[Row], line: Line, key: NodeKey) -> NodeSpec {
    let (r, m) = match line {
        Line::Row(r) => (r, None),
        Line::Occurrence(r, m) => (r, Some(m)),
    };
    let Some(row) = rows.get(r) else {
        return NodeSpec::new(key, Role::ListItem, TreeText::hexe(""));
    };
    match m {
        None => {
            let Some(best) = tool.issues.get(row.best()) else {
                return NodeSpec::new(key, Role::ListItem, TreeText::hexe(""));
            };
            let conf = ((row.confidence * 100.0).round() as i64).clamp(0, 100);
            let source = if row.passive { "passive" } else { "active" };
            let mut item = NodeSpec::new(
                key,
                Role::ListItem,
                render::issue_name(row, &best.view.name),
            )
            .value(TreeText::hexe(format!(
                "{} · {conf} · {source} · ×{}",
                super::sev_upper(row.severity),
                row.count()
            )));
            let at = render::issue_target(tool, row);
            if !at.is_empty() {
                item = item.description(TreeText::target(at));
            }
            item
        }
        Some(m) => {
            let Some(occ) = row.members.get(m).and_then(|i| tool.issues.get(*i)) else {
                return NodeSpec::new(key, Role::ListItem, TreeText::hexe(""));
            };
            NodeSpec::new(
                key,
                Role::ListItem,
                TreeText::hexe(render::occurrence_text(tool, occ)),
            )
        }
    }
}

/// The rerun form: one field per row, the three buttons, an open
/// dropdown's choices.
fn form(
    f: &RerunForm,
    show_focus: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let mut d = NodeSpec::new(slot("form"), Role::Dialog, TreeText::hexe("Rerun scan"))
        .context(ctx(Context::TextInput));
    let (sent, budget, issues) = f.was;
    let s = if issues == 1 { "" } else { "s" };
    d = d.value(TreeText::hexe(format!(
        "was {sent} of {budget} requests · {issues} issue{s}"
    )));
    d = d.state(if show_focus {
        NodeState::MODAL | NodeState::FOCUSED
    } else {
        NodeState::MODAL
    });
    for field in f.tab_order() {
        let id = Ids::field(field);
        let focused = f.focus == field && f.picker.is_none();
        let node = if field.is_button() {
            let k = match field {
                Field::Run => 0u8,
                Field::RunAsWas => 1,
                _ => 2,
            };
            let mut b = NodeSpec::new(
                field_key(field),
                Role::Button,
                TreeText::hexe(
                    field
                        .label()
                        .trim_start_matches("[ ")
                        .trim_end_matches(" ]"),
                ),
            )
            .action(act(
                resolve,
                id,
                Action::Scanner(ScannerCmd::FormButton(k)),
                ActionKind::Primary,
            ));
            if field == Field::Run && f.blocker().is_some() {
                b = b.state(NodeState::DISABLED);
            }
            b
        } else {
            let (role, value) = match field {
                Field::Check => (Role::ComboBox, f.check_text()),
                Field::Point if f.options.is_none() => (Role::ComboBox, "loading…".to_owned()),
                Field::Point => (Role::ComboBox, RerunForm::point_label(&f.point)),
                Field::Recipe => (Role::ComboBox, f.recipe_text()),
                Field::MaxRequests => (Role::TextInput, f.max.clone()),
                Field::Delay => (Role::TextInput, format!("{} ms", f.delay)),
                Field::Jitter => (Role::TextInput, format!("± {} ms", f.jitter)),
                Field::Calibrate => (Role::ComboBox, calibrate_text(f.calibrate, f.samples)),
                Field::SharedCookies => (Role::CheckBox, on_off(f.shared).to_owned()),
                Field::Target => (Role::TextInput, f.target.text().to_owned()),
                Field::Params => (Role::ComboBox, f.params_text()),
                _ => (Role::TextInput, String::new()),
            };
            let press = if field.is_dropdown() {
                ScannerCmd::FormOpen(field.index())
            } else {
                ScannerCmd::FormField(field.index())
            };
            let value = if field == Field::Target {
                TreeText::target(value)
            } else {
                TreeText::hexe(value)
            };
            let mut n = NodeSpec::new(field_key(field), role, TreeText::hexe(field.label()))
                .value(value)
                .action(act(
                    resolve,
                    id,
                    Action::Scanner(press),
                    ActionKind::Primary,
                ));
            if let Some(was) = f.was_text(field) {
                n = n.description(TreeText::hexe(format!("was {was}")));
            }
            n
        };
        let node = if focused {
            node.state(NodeState::FOCUSABLE | NodeState::FOCUSED)
        } else {
            node.state(NodeState::FOCUSABLE)
        };
        d = d.child(node);
    }
    if let Some(p) = &f.picker {
        let mut list = NodeSpec::new(slot("choices"), Role::ListBox, TreeText::hexe("Choices"))
            .count(Count {
                total: p.rows.len() as u64,
                first_shown: 0,
            });
        for (i, row) in p.rows.iter().enumerate() {
            let mut opt = NodeSpec::new(
                ordinal(i),
                Role::ListBoxOption,
                TreeText::hexe(row.label.clone()),
            )
            .action(act(
                resolve,
                Ids::pick(i),
                Action::Scanner(ScannerCmd::FormPick(u16::try_from(i).unwrap_or(u16::MAX))),
                ActionKind::Primary,
            ));
            if i == p.sel {
                opt = opt.state(if show_focus {
                    NodeState::SELECTED | NodeState::FOCUSED
                } else {
                    NodeState::SELECTED
                });
            }
            list = list.child(opt);
        }
        d = d.child(list);
    }
    d
}

/// The lens subtree for the dispatcher ([`crate::tools::ToolView::tree`]):
/// the rows around each selection (a page), focus as logic.
pub(super) fn lens_tree(tool: &Scanner) -> crate::dispatch::LensTree {
    const PAGE: usize = 24;
    let tasks = (
        crate::ui::kit::scrollbar::follow_top(tool.sel_task(), PAGE),
        PAGE,
    );
    let issues = (
        crate::ui::kit::scrollbar::follow_top(tool.sel_issue(), PAGE),
        PAGE,
    );
    let built = build(
        tool,
        &Windows {
            tasks,
            issues,
            issues_width: None,
        },
        true,
    );
    crate::dispatch::LensTree {
        spec: built.spec,
        resolve: built.resolve,
    }
}

/// The Scans view's tree in the snapshot format (the capture harness).
#[cfg(test)]
pub(crate) fn snapshot_of(state: &crate::app::AppState) -> Option<String> {
    let lens = state
        .tools
        .get(crate::tools::ToolId::Scanner.index())?
        .tree();
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(lens.spec);
    Some(crate::tree::snapshot(
        &crate::tree::TreeBuilder::new().build(root),
    ))
}
