//! The Jobs lens's Tools view as a semantic tree (ST5,
//! `docs/arch/semantic-tree.md` §16 WP-T5, schema in `docs/ux/jobs.md`
//! "Tree schema: the Tools view"): a pure function of the Jobs tool's
//! state. Under the window root sits `Lens(jobs)`, and under it the Tools
//! view's `TabPanel` (the Scans view is the Scanner's): what runs now, the
//! chosen host's jobs and scans, one item each keyed by [`NodeKey::Job`] or
//! [`NodeKey::Scan`] with its buttons, results and links, HEXE's browser
//! strip, the Output | Results pane with its find field (a scan's requests
//! while a scan is selected), and while open the Run a tool form or the
//! typed Edit command. The hosts are the left bar's page (`page.rs`).
//!
//! Beside the [`NodeSpec`] the builder returns the resolve table (§7),
//! which the dispatcher reads and the renderer takes clicks from ([`Ids`]
//! names the nodes it places). Every action resolves to the very `Action`
//! the keymap or the old click region gave.
//!
//! What a tool printed, a job's target and command and every result are
//! `Origin::Target`. Agents get `Read` only for what moves the view
//! (Output | Results, find next / previous / close, focus the find
//! field); running, cancelling, re-running a job, the browser's buttons,
//! the form and the Map jump are `Never` (§12).

use std::borrow::Cow;

use hexe_core::history::HistoryId;
use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, Count, NodeAction, NodeId, NodeKey,
    NodeSpec, NodeState, Role, TreeText,
};

use super::actions::JobsCmd;
use super::browser::{BrowserCmd, Strip};
use super::form::{FormFocus, RunForm};
use super::hosts::Item;
use super::render::{result_text, target_text};
use super::sections::Fact;
use super::{status_word, Jobs, Lower, OUTPUT, TABLE};
use crate::action::Action;
use crate::keymap::Context;
use crate::tools::proxy::columns;
use crate::tools::ToolView as _;
use crate::ui::roles::field::with_toggle;

/// Longest text kept as a node value.
const SUMMARY_CHARS: u16 = 120;
/// Most results described at once (a window from the first one drawn).
const RESULTS_WINDOW: usize = 256;
/// Most sections described at once (from the first one drawn).
const ITEMS_WINDOW: usize = 60;

/// One frame's Tools tree and its resolve table.
#[derive(Debug, Clone)]
pub(crate) struct JobsTree {
    /// The tree (the window root, `Lens(jobs)` its only child).
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it resolves to.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

impl JobsTree {
    /// The action node `id` offers as `name`, if it does.
    #[cfg(test)]
    pub(crate) fn resolve(&self, id: NodeId, name: &str) -> Option<&Action> {
        self.resolve
            .iter()
            .find(|(n, a, _)| *n == id && a.as_str() == name)
            .map(|(_, _, act)| act)
    }
}

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn node(key: NodeKey, role: Role, label: &'static str) -> NodeSpec {
    NodeSpec::new(key, role, TreeText::hexe(label))
}

fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

/// `text` without escapes or hidden characters, cut, as untrusted text.
fn untrusted(text: &str) -> TreeText {
    TreeText::target(columns::fit(&columns::clean(text), SUMMARY_CHARS))
}

/// The ids the renderer places nodes by.
pub(crate) struct Ids;

impl Ids {
    /// The Tools view's panel.
    pub fn tools() -> NodeId {
        NodeId::root(&crate::dispatch::root_key())
            .child(&slot("jobs"))
            .child(&slot("tools"))
    }

    /// The table pane.
    pub fn table() -> NodeId {
        Self::tools().child(&slot("table"))
    }

    /// `+ Run a tool` on the table's rule.
    pub fn run() -> NodeId {
        Self::table().child(&slot("run"))
    }

    /// A button of the browser strip (`refused`, `close`).
    pub fn browser(which: &'static str) -> NodeId {
        Self::table().child(&slot("browser")).child(&slot(which))
    }

    /// The list of the chosen host's jobs and scans.
    pub fn rows() -> NodeId {
        Self::table().child(&slot("rows"))
    }

    /// Result `at` in section `id`.
    pub fn section_result(id: NodeId, at: usize) -> NodeId {
        id.child(&slot("result-list"))
            .child(&NodeKey::Ordinal(u32::try_from(at).unwrap_or(u32::MAX)))
    }

    /// The host stepper's `prev` or `next`.
    pub fn host(which: &'static str) -> NodeId {
        Self::table().child(&slot("host")).child(&slot(which))
    }

    /// The *Running now* line.
    pub fn running() -> NodeId {
        Self::table().child(&slot("running"))
    }

    /// Its `+N`.
    pub fn running_more() -> NodeId {
        Self::running().child(&slot("more"))
    }

    /// Request `id` of the selected scan.
    pub fn request(id: HistoryId) -> NodeId {
        Self::lower()
            .child(&slot("requests"))
            .child(&NodeKey::History(id))
    }

    /// `‹ Jobs` on the opened pane's rule.
    pub fn back() -> NodeId {
        Self::lower().child(&slot("back"))
    }

    /// The Output | Results pane.
    pub fn lower() -> NodeId {
        Self::tools().child(&slot("lower"))
    }

    /// The pane's view tab (`output`, `results`).
    pub fn view(which: &'static str) -> NodeId {
        Self::lower().child(&slot("view")).child(&slot(which))
    }

    /// Result `i` of the shown job.
    pub fn result(i: usize) -> NodeId {
        Self::lower()
            .child(&slot("results"))
            .child(&NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX)))
    }

    /// `[ Show in Map ]`.
    pub fn show_in_map() -> NodeId {
        Self::lower().child(&slot("show-in-map"))
    }

    /// A part of the find row (`field`, `prev`, `next`, `close`).
    pub fn find(which: &'static str) -> NodeId {
        Self::lower().child(&slot("find")).child(&slot(which))
    }

    /// The Run a tool form.
    pub fn form() -> NodeId {
        Self::tools().child(&slot("form"))
    }

    /// The form's tool chip `i`.
    pub fn form_tool(form: &RunForm, i: usize) -> NodeId {
        let key = form.tools.get(i).map_or(
            NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX)),
            |t| tool_key(&t.id),
        );
        Self::form().child(&slot("tool")).child(&key)
    }

    /// The form's field `n` (1 target, 2 wordlist) or its checkbox.
    pub fn form_field(n: u8) -> NodeId {
        Self::form().child(&slot(match n {
            1 => "target",
            2 => "wordlist",
            _ => "sources",
        }))
    }

    /// The form's buttons (`review`, `cancel`).
    pub fn form_button(which: &'static str) -> NodeId {
        Self::form().child(&slot("buttons")).child(&slot(which))
    }
}

/// A tool chip's key: its id when it is a valid slot name (the registry
/// ids are `[a-z0-9_-]`), else its position.
fn tool_key(id: &str) -> NodeKey {
    let valid = !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    if valid {
        NodeKey::Slot(Cow::Owned(id.to_owned()))
    } else {
        NodeKey::Slot(Cow::Borrowed("tool"))
    }
}

impl Jobs {
    /// The tree key of `item`; `None` for a scan the Scanner dropped.
    pub(super) fn item_key(&self, item: Item) -> Option<NodeKey> {
        Some(match item {
            Item::Job(id) => NodeKey::Job(id),
            Item::Scan(n) => NodeKey::Scan(self.scan_line(n)?.task.id.clone()),
        })
    }

    /// The node of `item`'s section.
    pub(super) fn item_id(&self, item: Item) -> Option<NodeId> {
        Some(Ids::rows().child(&self.item_key(item)?))
    }

    /// The node of `item` on the *Running now* line.
    pub(super) fn running_id(&self, item: Item) -> Option<NodeId> {
        Some(Ids::running().child(&self.item_key(item)?))
    }
}

/// The builder's working state: the resolve table as it grows.
struct B {
    resolve: Vec<(NodeId, ActionName, Action)>,
}

impl B {
    /// `action` on node `id` under its keymap id and title.
    fn act(
        &mut self,
        id: NodeId,
        action: Action,
        kind: ActionKind,
        agent: AgentExposure,
    ) -> NodeAction {
        let name = action.id();
        let a = NodeAction::new(name, action.title(), kind).agent(agent);
        self.resolve.push((id, ActionName::new(name), action));
        a
    }

    fn cmd(
        &mut self,
        id: NodeId,
        cmd: JobsCmd,
        kind: ActionKind,
        agent: AgentExposure,
    ) -> NodeAction {
        self.act(id, Action::Jobs(cmd), kind, agent)
    }
}

const READ: AgentExposure = AgentExposure::Read;
const NEVER: AgentExposure = AgentExposure::Never;

/// The Tools view's tree for this frame. `show_focus`: mark the focused
/// pane's node `FOCUSED` (the dispatcher always does; focus is logic).
pub(crate) fn build(j: &Jobs, show_focus: bool) -> JobsTree {
    let mut b = B {
        resolve: Vec::new(),
    };
    let tools_id = Ids::tools();
    let mut panel = node(slot("tools"), Role::TabPanel, "Tools")
        .context(ctx(Context::Jobs))
        .action(b.cmd(tools_id, JobsCmd::New, ActionKind::Secondary, NEVER));
    let modal = j.form.is_some() || j.editing.is_some();
    let focus = (show_focus && !modal).then(|| j.panes().focus());
    panel = panel.child(table(j, focus == Some(TABLE) && !j.keys_on_page(), &mut b));
    panel = panel.child(lower(
        j,
        focus == Some(OUTPUT),
        show_focus && !modal,
        &mut b,
    ));
    if let Some(f) = &j.form {
        panel = panel.child(form(f, show_focus, &mut b));
    }
    if j.editing.is_some() {
        // PT-G2.3: the typed Edit command (Map's dialog, drawn by its own
        // module) holds the keys; its fields are the Map's schema
        // (`map.md` §26.1).
        let mut d =
            node(slot("edit"), Role::Dialog, "Edit command").context(ctx(Context::TextInput));
        d = d.state(if show_focus {
            NodeState::MODAL | NodeState::FOCUSED
        } else {
            NodeState::MODAL
        });
        panel = panel.child(d);
    }
    let lens = NodeSpec::new(
        slot("jobs"),
        Role::Lens(Cow::Borrowed("jobs")),
        TreeText::hexe("Jobs"),
    )
    .child(panel);
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(lens);
    JobsTree {
        spec: root,
        resolve: b.resolve,
    }
}

/// The jobs pane: what runs now, the chosen host, Run a tool, the browser
/// strip, the host's jobs and scans.
fn table(j: &Jobs, focused: bool, b: &mut B) -> NodeSpec {
    let running = j.by.running.len();
    let mut pane = node(slot("table"), Role::Region, "Jobs");
    if running > 0 {
        pane = pane.value(TreeText::hexe(format!("{running} running")));
    }
    pane = pane.child(node(slot("run"), Role::Button, "Run a tool").action(b.cmd(
        Ids::run(),
        JobsCmd::New,
        ActionKind::Primary,
        NEVER,
    )));
    pane = overview(j, pane, b);
    match j.browser.strip() {
        Some(Strip::Running(segs)) => {
            let text: Vec<&str> = segs.iter().map(|s| s.text.as_str()).collect();
            // Host names come from the browser's traffic.
            let mut strip =
                node(slot("browser"), Role::Status, "Browser").value(untrusted(&text.join(" · ")));
            if segs.iter().any(|s| s.opens_list) {
                strip = strip.child(node(slot("refused"), Role::Button, "Refused hosts").action(
                    b.act(
                        Ids::browser("refused"),
                        Action::Browser(BrowserCmd::RefusedHosts),
                        ActionKind::Primary,
                        NEVER,
                    ),
                ));
            }
            strip = strip.child(node(slot("close"), Role::Button, "Close").action(b.act(
                Ids::browser("close"),
                Action::Browser(BrowserCmd::Close),
                ActionKind::Primary,
                NEVER,
            )));
            pane = pane.child(strip);
        }
        Some(Strip::Unavailable(why)) => {
            pane = pane
                .child(node(slot("browser"), Role::Alert, "Browser").value(TreeText::hexe(why)));
        }
        None => {}
    }
    // The chosen host's sections from the first one on screen, and the
    // selected one wherever it is.
    let top = j.top();
    let mut rows = node(slot("rows"), Role::List, "Jobs")
        .context(ctx(Context::List))
        .count(Count {
            total: j.by.items.len() as u64,
            first_shown: top as u64,
        })
        .state(NodeState::FOCUSABLE);
    if focused && !j.find_editing() {
        rows = rows.state(NodeState::FOCUSED);
    }
    for (i, item) in j.by.items.iter().enumerate() {
        let shown = (top..top.saturating_add(ITEMS_WINDOW)).contains(&i);
        if shown || j.picked() == Some(*item) {
            if let Some(n) = section(j, *item, b) {
                rows = rows.child(n);
            }
        }
    }
    if j.by.items.is_empty() {
        rows = rows.child(
            node(slot("empty"), Role::Paragraph, "Empty").value(TreeText::hexe("No jobs yet")),
        );
    }
    pane.child(rows)
}

/// *Running now* and the host stepper: what the pane's rule and the line
/// above it offer.
fn overview(j: &Jobs, mut pane: NodeSpec, b: &mut B) -> NodeSpec {
    if !j.by.running.is_empty() {
        let mut list = node(slot("running"), Role::List, "Running now");
        for item in &j.by.running {
            let (Some(key), Some(id)) = (j.item_key(*item), j.running_id(*item)) else {
                continue;
            };
            let cmd = match item {
                Item::Job(id) => JobsCmd::GoJob(*id),
                Item::Scan(n) => JobsCmd::GoScan(*n),
            };
            list = list.child(
                NodeSpec::new(key, Role::ListItem, TreeText::hexe("Running"))
                    .value(untrusted(&j.running_words(*item)))
                    .state(NodeState::BUSY)
                    .action(b.cmd(id, cmd, ActionKind::Primary, READ)),
            );
        }
        pane =
            pane.child(list.child(
                node(slot("more"), Role::Button, "Next running").action(b.cmd(
                    Ids::running_more(),
                    JobsCmd::NextRunning,
                    ActionKind::Primary,
                    READ,
                )),
            ));
    }
    if let Some(h) = j.host_at().and_then(|i| j.by.hosts.get(i)) {
        let mut group = node(slot("host"), Role::Group, "Host")
            .value(untrusted(h.key.name()))
            .description(TreeText::hexe(super::page::host_words(h)));
        if j.by.hosts.len() > 1 {
            for (k, label, cmd) in [
                ("prev", "Previous host", JobsCmd::HostPrev),
                ("next", "Next host", JobsCmd::HostNext),
            ] {
                group = group.child(node(slot(k), Role::Button, label).action(b.cmd(
                    Ids::host(k),
                    cmd,
                    ActionKind::Primary,
                    READ,
                )));
            }
        }
        pane = pane.child(group);
    }
    pane
}

/// One job or scan: its title, what it says, its buttons, results and
/// links.
fn section(j: &Jobs, item: Item, b: &mut B) -> Option<NodeSpec> {
    let (key, id, title) = (j.item_key(item)?, j.item_id(item)?, j.title_of(item)?);
    let label = match item {
        Item::Job(id) => format!("Job #{}", id.0),
        Item::Scan(n) => format!("Scan #{n}"),
    };
    let mut n = NodeSpec::new(key, Role::ListItem, TreeText::hexe(label))
        .value(untrusted(&format!("{} {}", title.name, title.part)))
        .description(TreeText::hexe(format!("{} · {}", title.word, title.when)))
        .state(NodeState::FOCUSABLE);
    if j.by.running.contains(&item) {
        n = n.state(NodeState::BUSY);
    }
    if j.picked() == Some(item) {
        n = n.state(NodeState::SELECTED);
    }
    let mut results = node(slot("results"), Role::List, "Results");
    let mut any = false;
    for (k, f) in j.facts(item).into_iter().enumerate() {
        let ord = NodeKey::Ordinal(u32::try_from(k).unwrap_or(u32::MAX));
        match f {
            Fact::Buttons(buttons, _) => {
                for p in buttons {
                    let bid = id.child(&slot(p.key));
                    n = n.child(node(slot(p.key), Role::Button, p.label).action(b.act(
                        bid,
                        p.action,
                        ActionKind::Primary,
                        NEVER,
                    )));
                }
            }
            Fact::Progress(p) => {
                n = n.child(
                    NodeSpec::new(ord, Role::Status, TreeText::hexe("Progress"))
                        .value(TreeText::hexe(super::sections::progress_words(&p))),
                );
            }
            Fact::Text(text, ..) => {
                n = n.child(
                    NodeSpec::new(ord, Role::Paragraph, TreeText::hexe("Note"))
                        .value(untrusted(&text)),
                );
            }
            Fact::Issue(severity, name) => {
                n = n.child(
                    NodeSpec::new(ord, Role::Paragraph, TreeText::hexe("Issue"))
                        .value(untrusted(&name))
                        .description(TreeText::hexe(severity.label())),
                );
            }
            Fact::Result { at, fresh, text } => {
                let Item::Job(job) = item else { continue };
                any = true;
                let at32 = u32::try_from(at).unwrap_or(u32::MAX);
                let mut r = NodeSpec::new(
                    NodeKey::Ordinal(at32),
                    Role::ListItem,
                    TreeText::hexe("Result"),
                )
                .value(untrusted(&text))
                .action(b.cmd(
                    Ids::section_result(id, at),
                    JobsCmd::GoResult(job, at32),
                    ActionKind::Primary,
                    READ,
                ));
                if let Some(new) = fresh {
                    r = r.description(TreeText::hexe(if new { "new" } else { "known" }));
                }
                results = results.child(r);
            }
            Fact::Link(k, text, action) => {
                let lid = id.child(&slot(k));
                n = n.child(
                    node(slot(k), Role::Button, "Open")
                        .value(TreeText::hexe(text))
                        .action(b.act(lid, action, ActionKind::Primary, READ)),
                );
            }
        }
    }
    if any {
        // A key of its own: the `results` link beside it opens them all.
        results.key = slot("result-list");
        n = n.child(results);
    }
    Some(n)
}

/// The pane of the selected scan: the requests it sent.
fn requests(j: &Jobs, focused: bool, b: &mut B) -> NodeSpec {
    let q = &j.requests;
    let mut list = node(slot("requests"), Role::List, "Requests").count(Count {
        total: q.rows.len() as u64,
        first_shown: q.top as u64,
    });
    for (i, r) in q.rows.iter().enumerate().skip(q.top).take(RESULTS_WINDOW) {
        let mut n = NodeSpec::new(
            NodeKey::History(r.id),
            Role::ListItem,
            TreeText::hexe(format!("#{}", r.id.0)),
        )
        .value(untrusted(&super::requests::request_text(r)))
        .description(TreeText::hexe(columns::status_text(r)))
        .state(NodeState::FOCUSABLE)
        .action(b.act(
            Ids::request(r.id),
            super::requests::in_traffic(r.id),
            ActionKind::Primary,
            NEVER,
        ));
        if i == q.cursor {
            n = n.state(NodeState::SELECTED);
        }
        list = list.child(n);
    }
    let mut pane = node(slot("lower"), Role::Region, "Requests").state(NodeState::FOCUSABLE);
    if focused {
        pane = pane.state(NodeState::FOCUSED);
    }
    pane.child(back(b)).child(list)
}

/// `‹ Jobs`: from the opened pane back to the sections.
fn back(b: &mut B) -> NodeSpec {
    node(slot("back"), Role::Button, "Jobs").action(b.act(
        Ids::back(),
        Action::Cancel,
        ActionKind::Secondary,
        NEVER,
    ))
}

/// The Output | Results pane.
fn lower(j: &Jobs, focused: bool, can_focus: bool, b: &mut B) -> NodeSpec {
    if j.by.scan.is_some() {
        return requests(j, focused, b);
    }
    let title = match j.lower {
        Lower::Output => "Output",
        Lower::Results => "Results",
    };
    let mut pane = node(slot("lower"), Role::Region, title)
        .state(NodeState::FOCUSABLE)
        .child(back(b));
    // The find field holds the keys while typed in, whichever pane has
    // focus (the view's chain is then `text_input · jobs`).
    let typing = j.find_editing();
    if focused && !typing {
        pane = pane.state(NodeState::FOCUSED);
    }
    let Some(row) = j.selected_row() else {
        return pane.child(
            node(slot("empty"), Role::Paragraph, "Empty").value(TreeText::hexe("No job selected")),
        );
    };
    let mut view = node(slot("view"), Role::TabList, "View");
    for (k, label, which, cmd) in [
        ("output", "Output", Lower::Output, JobsCmd::Output),
        ("results", "Results", Lower::Results, JobsCmd::Results),
    ] {
        let mut tab = node(slot(k), Role::Tab, label).action(b.cmd(
            Ids::view(k),
            cmd,
            ActionKind::Primary,
            READ,
        ));
        if j.lower == which {
            tab = tab.state(NodeState::SELECTED);
        }
        view = view.child(tab);
    }
    pane = pane.child(view);
    pane = pane.child(
        node(slot("about"), Role::Label, "Job").value(untrusted(&format!(
            "#{} {} · {} · {}",
            row.id.0,
            row.label,
            status_word(row),
            target_text(&row.target, &row.hosts)
        ))),
    );
    pane = pane
        .child(node(slot("command"), Role::Code, "Command").value(untrusted(&row.display_command)));
    match j.lower {
        Lower::Output => {
            let lines = &j.shown.lines;
            let last = lines
                .iter()
                .rev()
                .map(|l| l.text.as_str())
                .find(|l| !l.trim().is_empty())
                .unwrap_or("");
            let mut log = node(slot("output"), Role::Log, "Output").count(Count {
                total: lines.len() as u64,
                first_shown: 0,
            });
            if !last.is_empty() {
                log = log.value(untrusted(last));
            }
            pane = pane.child(log);
        }
        Lower::Results => {
            let results = j.results();
            let first = j.result_top.min(results.len());
            let mut list = node(slot("results"), Role::List, "Results").count(Count {
                total: results.len() as u64,
                first_shown: first as u64,
            });
            let cursor = j
                .cursor_result()
                .map(|_| j.result_cursor.min(results.len().saturating_sub(1)));
            for (i, d) in results.iter().enumerate().skip(first).take(RESULTS_WINDOW) {
                let mut item = NodeSpec::new(
                    NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX)),
                    Role::ListItem,
                    TreeText::hexe("Result"),
                )
                .value(untrusted(&result_text(d)))
                .state(NodeState::FOCUSABLE);
                if cursor == Some(i) {
                    item = item.state(NodeState::SELECTED);
                }
                list = list.child(item);
            }
            pane = pane.child(list);
            if j.map_target().is_some() {
                pane = pane.child(
                    node(slot("show-in-map"), Role::Button, "Show in Map").action(b.cmd(
                        Ids::show_in_map(),
                        JobsCmd::ShowInServices,
                        ActionKind::Primary,
                        NEVER,
                    )),
                );
            }
        }
    }
    if let Some(f) = j.find() {
        let mut find = node(slot("find"), Role::Group, "Find");
        let mut field = node(
            slot("field"),
            if f.editing {
                Role::TextInput
            } else {
                Role::Button
            },
            "Find",
        )
        .action(b.act(
            Ids::find("field"),
            Action::Search,
            ActionKind::Primary,
            READ,
        ));
        if !f.input.text().is_empty() {
            // The user's text.
            field = field.value(untrusted(f.input.text()));
        }
        if f.editing {
            field = field.context(ctx(Context::TextInput));
            if can_focus {
                field = field.state(NodeState::FOCUSED);
            }
        }
        find = find.child(field);
        let count = f.count_text();
        if !count.is_empty() {
            find = find
                .child(node(slot("count"), Role::Status, "Matches").value(TreeText::hexe(count)));
        }
        for (k, label, cmd) in [
            ("prev", "Previous match", JobsCmd::FindPrev),
            ("next", "Next match", JobsCmd::FindNext),
            ("close", "Close find", JobsCmd::FindClose),
        ] {
            find = find.child(node(slot(k), Role::Button, label).action(b.cmd(
                Ids::find(k),
                cmd,
                ActionKind::Primary,
                READ,
            )));
        }
        pane = pane.child(find);
    }
    pane
}

/// The Run a tool form: tool chips, fields, the checkbox, its buttons.
fn form(f: &RunForm, show_focus: bool, b: &mut B) -> NodeSpec {
    // Every key reads as text input first, as the form's chain always was.
    let mut d = node(slot("form"), Role::Dialog, "Run a tool").context(ctx(Context::TextInput));
    d = d.state(if show_focus {
        NodeState::MODAL | NodeState::FOCUSED
    } else {
        NodeState::MODAL
    });
    if let Some(note) = &f.note {
        // It quotes a stored command.
        d = d.child(node(slot("note"), Role::Paragraph, "Note").value(untrusted(note)));
    }
    // The field with the form's focus is `FOCUSED` too, so a key its role
    // owns reaches it (rule 12: Tab completes the wordlist).
    let focus_state = |on: bool| match (on, show_focus) {
        (true, true) => NodeState::FOCUSABLE | NodeState::SELECTED | NodeState::FOCUSED,
        (true, false) => NodeState::FOCUSABLE | NodeState::SELECTED,
        _ => NodeState::FOCUSABLE,
    };
    let mut tools = node(
        slot("tool"),
        Role::Field(hexe_core::field::FieldKind::Choice {
            choices: Vec::new(),
            default: String::new(),
        }),
        "Tool",
    )
    .state(focus_state(f.focus == FormFocus::Tool));
    if let Some(t) = f.tools.get(f.tool) {
        tools = tools.value(untrusted(&t.id));
    }
    let mut seen = std::collections::HashSet::new();
    for (i, t) in f.tools.iter().enumerate() {
        let key = tool_key(&t.id);
        if !seen.insert(key.clone()) {
            continue;
        }
        // A `[tools.<id>]` entry's id is the user's config text.
        let mut chip = NodeSpec::new(key, Role::ListBoxOption, TreeText::hexe("Tool"))
            .value(untrusted(&t.id))
            .action(b.cmd(
                Ids::form_tool(f, i),
                JobsCmd::FormTool(u8::try_from(i).unwrap_or(0)),
                ActionKind::Primary,
                NEVER,
            ));
        if t.missing.is_some() {
            chip.description = Some(TreeText::hexe("not installed"));
        }
        if i == f.tool {
            chip = chip.state(NodeState::SELECTED);
        }
        tools = tools.child(chip);
    }
    d = d.child(tools);
    let text_kind = || {
        Role::Field(hexe_core::field::FieldKind::Text {
            max: 4096,
            default: String::new(),
            hint: String::new(),
        })
    };
    d = d.child(
        node(slot("target"), text_kind(), "Target")
            .value(untrusted(f.target.text()))
            .state(focus_state(f.focus == FormFocus::Target))
            .action(b.cmd(
                Ids::form_field(1),
                JobsCmd::FormField(1),
                ActionKind::Primary,
                NEVER,
            )),
    );
    if f.wants_wordlist() {
        // A path: the role completes it on Tab (rule 12).
        let wordlist = node(slot("wordlist"), crate::ui::roles::field::PATH, "Wordlist")
            .value(untrusted(f.wordlist.text()))
            .state(focus_state(f.focus == FormFocus::Wordlist))
            .action(b.cmd(
                Ids::form_field(2),
                JobsCmd::FormField(2),
                ActionKind::Primary,
                NEVER,
            ));
        let wordlist = crate::ui::roles::field::with_note(
            wordlist,
            f.wordlist_complete.note(f.wordlist.text()),
        );
        d = d.child(crate::ui::roles::field::with_complete(
            wordlist,
            Ids::form_field(2),
            &mut b.resolve,
        ));
    }
    if f.wants_all_sources() {
        let action = Action::Jobs(JobsCmd::FormCheck);
        let sources = node(
            slot("sources"),
            Role::Field(hexe_core::field::FieldKind::Bool { default: true }),
            "All sources",
        )
        .value(TreeText::hexe(if f.all_sources { "on" } else { "off" }))
        .state(focus_state(f.focus == FormFocus::AllSources))
        .action(b.cmd(
            Ids::form_field(3),
            JobsCmd::FormCheck,
            ActionKind::Primary,
            NEVER,
        ));
        // Rule 12: the shared toggle name next to the tool's own id.
        d = d.child(with_toggle(
            sources,
            Ids::form_field(3),
            &action,
            &mut b.resolve,
        ));
    }
    if let Some(e) = &f.error {
        // It may quote the typed target.
        d = d.child(node(slot("error"), Role::Alert, "Error").value(untrusted(e)));
    }
    let buttons = node(slot("buttons"), Role::Toolbar, "Buttons")
        .child(node(slot("review"), Role::Button, "Review").action(b.act(
            Ids::form_button("review"),
            Action::Confirm,
            ActionKind::Primary,
            NEVER,
        )))
        .child(node(slot("cancel"), Role::Button, "Cancel").action(b.act(
            Ids::form_button("cancel"),
            Action::Cancel,
            ActionKind::Secondary,
            NEVER,
        )));
    d.child(buttons)
}

/// The Tools view's tree in the snapshot format, from the app's state
/// (captures, `docs/arch/semantic-tree.md` §15).
#[cfg(test)]
pub(crate) fn snapshot_of(state: &crate::app::AppState) -> Option<String> {
    let j = state
        .tools
        .get(crate::tools::ToolId::Tools.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Jobs>())?;
    let built = build(j, true);
    Some(crate::tree::snapshot(
        &crate::tree::TreeBuilder::new().build(built.spec),
    ))
}
