//! The Jobs lens's Tools view as a semantic tree (ST5,
//! `docs/arch/semantic-tree.md` §16 WP-T5, schema in `docs/ux/jobs.md`
//! "Tree schema: the Tools view"): a pure function of the Jobs tool's
//! state. Under the window root sits `Lens(jobs)`, and under it the Tools
//! view's `TabPanel` (the Scans view is the Scanner's): the jobs table with
//! one row per job keyed by [`NodeKey::Job`], HEXE's browser strip, the
//! Output | Results pane with its find field, and while open the Run a
//! tool form or the typed Edit command.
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

use hexe_core::jobs::JobId;
use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, Count, NodeAction, NodeId, NodeKey,
    NodeSpec, NodeState, Role, TreeText,
};

use super::actions::{JobColumn, JobsCmd};
use super::browser::{BrowserCmd, Strip};
use super::form::{FormFocus, RunForm};
use super::render::{result_text, target_text};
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

    /// The jobs table.
    pub fn rows() -> NodeId {
        Self::table().child(&slot("rows"))
    }

    /// The row of job `id`.
    pub fn row(id: JobId) -> NodeId {
        Self::rows().child(&NodeKey::Job(id))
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
    panel = panel.child(table(j, focus == Some(TABLE), &mut b));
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

/// The table pane: Run a tool, the browser strip, the job rows.
fn table(j: &Jobs, focused: bool, b: &mut B) -> NodeSpec {
    let running = j
        .rows
        .iter()
        .filter(|r| r.state == hexe_core::jobs::JobState::Running)
        .count();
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
    // The table: a header row (a click sorts, again: reverses), then the
    // rows from the first one on screen.
    let header_id = Ids::rows().child(&crate::ui::roles::table::header_key());
    let columns: Vec<crate::ui::roles::table::HeaderColumn<'_>> = JobColumn::ALL
        .iter()
        .map(|c| crate::ui::roles::table::HeaderColumn {
            key: slot(column_slot(*c)),
            label: column_header(*c),
            action: Some(Action::Jobs(JobsCmd::SortBy(*c))),
            sort: (j.sort.column == *c).then_some(j.sort.dir),
            hidden: false,
        })
        .collect();
    let header = crate::ui::roles::table::sort_header(header_id, &columns, &mut b.resolve, READ);
    let top = j.top();
    let mut rows = node(slot("rows"), Role::Table, "Jobs")
        .context(ctx(Context::List))
        .count(Count {
            total: j.rows.len() as u64,
            first_shown: top as u64,
        })
        .state(NodeState::FOCUSABLE)
        .child(header);
    if focused && !j.find_editing() {
        rows = rows.state(NodeState::FOCUSED);
    }
    for r in j.rows.iter().skip(top) {
        let mut item = NodeSpec::new(
            NodeKey::Job(r.id),
            Role::Row,
            TreeText::hexe(format!("#{}", r.id.0)),
        )
        .value(untrusted(&format!(
            "{} · {}",
            r.label,
            target_text(&r.target, &r.hosts)
        )))
        .state(NodeState::FOCUSABLE);
        item.description = Some(TreeText::hexe(status_word(r)));
        if r.state == hexe_core::jobs::JobState::Running {
            item = item.state(NodeState::BUSY);
        }
        if j.selected == Some(r.id) {
            item = item.state(NodeState::SELECTED);
        }
        let cells = [
            TreeText::hexe(status_word(r)),
            TreeText::hexe(format!("#{}", r.id.0)),
            TreeText::target(columns::clean(&r.label)),
            TreeText::target(columns::clean(&r.target)),
            TreeText::hexe(r.started.map_or_else(|| "—".to_owned(), columns::clock)),
            TreeText::hexe(
                r.duration(j.clock)
                    .map_or_else(|| "—".to_owned(), super::render::duration_text),
            ),
            TreeText::hexe(super::render::exit_text(r)),
        ];
        for (c, text) in JobColumn::ALL.into_iter().zip(cells) {
            item = item.child(node(slot(column_slot(c)), Role::Cell, column_header(c)).value(text));
        }
        rows = rows.child(item);
    }
    if j.rows.is_empty() {
        rows = rows.child(
            node(slot("empty"), Role::Paragraph, "Empty").value(TreeText::hexe("No jobs yet")),
        );
    }
    pane.child(rows)
}

/// A column's slot name (its key among the header's and cells' siblings).
pub(super) fn column_slot(c: JobColumn) -> &'static str {
    match c {
        JobColumn::Status => "status",
        JobColumn::Id => "id",
        JobColumn::Action => "action",
        JobColumn::Target => "target",
        JobColumn::Started => "started",
        JobColumn::Duration => "duration",
        JobColumn::Exit => "exit",
    }
}

/// A column's heading; times are UTC, labelled as in Proxy history and
/// Logger.
pub(super) fn column_header(c: JobColumn) -> &'static str {
    match c {
        JobColumn::Status => "Status",
        JobColumn::Id => "#",
        JobColumn::Action => "Action",
        JobColumn::Target => "Target",
        JobColumn::Started => "UTC",
        JobColumn::Duration => "Duration",
        JobColumn::Exit => "Exit",
    }
}

/// The Output | Results pane.
fn lower(j: &Jobs, focused: bool, can_focus: bool, b: &mut B) -> NodeSpec {
    let title = match j.lower {
        Lower::Output => "Output",
        Lower::Results => "Results",
    };
    let mut pane = node(slot("lower"), Role::Region, title).state(NodeState::FOCUSABLE);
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
