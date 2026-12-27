//! Findings' semantic tree (ST5, `docs/arch/semantic-tree.md` §16 WP-T5,
//! schema in `docs/ux/findings.md` "Tree schema"): a pure function of the
//! Findings tool's state. Under the window root sits `Lens(findings)`;
//! under it the list region (unless the list is the left bar's page,
//! `side.rs`), then what the view shows: the finding as a page
//! (`page.rs`), or its rare fields (one node per detail row, its chips and
//! links as buttons) with the Viewer, or the Viewer alone; and, while open,
//! the export / import `Dialog`.
//!
//! Beside the [`NodeSpec`] the builder returns the lens's resolve table
//! (§7: node id + action name → [`Action`]), which the dispatcher reads
//! and the renderer takes clicks from ([`Ids`] names the nodes it places).
//! Every action resolves to the very `Action` the keymap or the old click
//! region gave, so keys and clicks behave as before.
//!
//! Text a finding holds (titles, hosts, assets, references, tags, Markdown
//! fields, evidence lines) may come from a target or an import and is
//! `Origin::Target`; HEXE's own labels are `Origin::Hexe`. Agents get
//! `Read` only for what moves the view (filter, open a finding or a place,
//! switch an exchange's side, list duplicates); nothing that writes a
//! finding, a file or sends anything is exposed (§12). The user's note is
//! private: its node says how long it is and whether it is saved.

use std::borrow::Cow;

use hexe_core::findings::export::ExportFormat;
use hexe_core::findings::{EvidenceKind, Severity, Side, Status};
use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, Count, NodeAction, NodeId, NodeKey,
    NodeSpec, NodeState, Role, TreeText,
};

use super::actions::{self, status_word, FindingsCmd};
use super::detail::{self, Row};
use super::transfer::{Field, Scope, TransferForm, TransferKind};
use super::{evidence_line, Content, Findings, Input, Open, Shown, DETAIL, LIST, PAGE, VIEWER};
use crate::action::Action;
use crate::keymap::Context;
use crate::tools::proxy::columns;
use crate::ui::roles::field::{with_complete, with_note, with_toggle, PATH};
use crate::ui::roles::message;

/// Longest text kept as a node value (the builder caps every text at
/// 4 KiB anyway).
const SUMMARY_CHARS: u16 = 120;

/// One frame's Findings tree and its resolve table.
#[derive(Debug, Clone)]
pub(crate) struct FindingsTree {
    /// The tree (the window root, `Lens(findings)` its only child).
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it resolves to.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

impl FindingsTree {
    /// The action node `id` offers as `name`, if it does.
    #[cfg(test)]
    pub(crate) fn resolve(&self, id: NodeId, name: &str) -> Option<&Action> {
        self.resolve
            .iter()
            .find(|(n, a, _)| *n == id && a.as_str() == name)
            .map(|(_, _, act)| act)
    }
}

pub(super) fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn owned(s: String) -> NodeKey {
    NodeKey::Slot(Cow::Owned(s))
}

pub(super) fn node(key: NodeKey, role: Role, label: &'static str) -> NodeSpec {
    NodeSpec::new(key, role, TreeText::hexe(label))
}

pub(super) fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

/// `text` cleaned (no escapes, no hidden characters) and cut, as a
/// target's (or an import's) text.
pub(super) fn untrusted(text: &str) -> TreeText {
    TreeText::target(columns::fit(&columns::clean(text), SUMMARY_CHARS))
}

/// A transfer row's slot name.
fn field_slot(field: Field) -> &'static str {
    match field {
        Field::Format => "format",
        Field::Scope => "scope",
        Field::Statuses => "statuses",
        Field::Bytes => "bytes",
        Field::Redact => "redact",
        Field::Path => "path",
    }
}

/// The ids the renderer places nodes by (the same key paths the builder
/// uses, so a node and its rect always agree).
pub(crate) struct Ids;

impl Ids {
    /// `Lens(findings)`.
    pub fn lens() -> NodeId {
        NodeId::root(&crate::dispatch::root_key()).child(&slot("findings"))
    }

    /// The finding as a page.
    pub fn page() -> NodeId {
        Self::lens().child(&slot("page"))
    }

    /// The Detail pane.
    pub fn detail_pane() -> NodeId {
        Self::lens().child(&slot("detail"))
    }

    /// The detail rows.
    pub fn detail_rows() -> NodeId {
        Self::detail_pane().child(&slot("rows"))
    }

    /// Detail row `row` of the open finding.
    pub fn detail_row(f: &Findings, row: Row) -> Option<NodeId> {
        let o = f.open.as_ref()?;
        let mut id = Self::detail_rows();
        for k in row_path(f, o, row)? {
            id = id.child(&k);
        }
        Some(id)
    }

    /// The button `key` inside detail row `row` (a chip, a link).
    pub fn detail_button(f: &Findings, row: Row, key: &NodeKey) -> Option<NodeId> {
        Some(Self::detail_row(f, row)?.child(key))
    }

    /// The Viewer pane.
    pub fn viewer() -> NodeId {
        Self::lens().child(&slot("viewer"))
    }

    /// The Viewer's shown evidence (an exchange side, a note).
    pub fn evidence() -> NodeId {
        Self::viewer().child(&slot("evidence"))
    }

    /// The Viewer's side tab of an exchange.
    pub fn side(side: Side) -> NodeId {
        Self::viewer().child(&slot("side")).child(&slot(match side {
            Side::Request => "request",
            Side::Response => "response",
        }))
    }

    /// The export / import dialog.
    pub fn dialog() -> NodeId {
        Self::lens().child(&slot("transfer"))
    }

    /// Control `value` of row `field` of the dialog (a chip; the row
    /// itself for a checkbox or the path).
    pub fn pick(form: &TransferForm, field: Field, value: usize) -> NodeId {
        let row = Self::dialog().child(&slot(field_slot(field)));
        match field {
            Field::Format | Field::Scope | Field::Statuses => {
                row.child(&owned(pick_slot(form, field, value)))
            }
            Field::Bytes | Field::Redact | Field::Path => row,
        }
    }

    /// The dialog's buttons (`submit`, `cancel`).
    pub fn dialog_button(which: &'static str) -> NodeId {
        Self::dialog().child(&slot("buttons")).child(&slot(which))
    }
}

/// The slot of chip `value` in a transfer chip row.
fn pick_slot(_form: &TransferForm, field: Field, value: usize) -> String {
    match field {
        Field::Format => ExportFormat::ALL
            .get(value)
            .map_or("format", |x| match x {
                ExportFormat::Markdown => "markdown",
                ExportFormat::MarkdownDir => "markdown-dir",
                ExportFormat::Json => "json",
            })
            .to_owned(),
        Field::Scope => Scope::ALL
            .get(value)
            .map_or("scope", |s| match s {
                Scope::All => "all",
                Scope::Filtered => "filtered",
                Scope::Selected => "selected",
            })
            .to_owned(),
        _ => Status::ALL
            .get(value)
            .map_or("status", |s| actions::status_chip(*s))
            .to_owned(),
    }
}

/// The key path of detail row `row` under the detail rows node: most rows
/// are named slots; a possible duplicate is the other finding; assets,
/// references and evidence items (no domain id in the tree vocabulary)
/// are ordinals inside their group.
fn row_path(f: &Findings, o: &Open, row: Row) -> Option<Vec<NodeKey>> {
    Some(match row {
        Row::Notice => vec![slot("notice")],
        Row::Duplicate(i) => {
            let h = f.hints.get(&o.finding.id)?.get(i)?;
            vec![NodeKey::Finding(h.id)]
        }
        Row::MoreDuplicates => vec![slot("more-duplicates")],
        Row::Title => vec![slot("title")],
        Row::Status => vec![slot("status")],
        Row::Severity => vec![slot("severity")],
        Row::Cvss => vec![slot("cvss")],
        Row::Metric(i) => {
            let def = detail::metric_def(i)?;
            vec![owned(format!("metric-{}", def.key.to_ascii_lowercase()))]
        }
        Row::MoreMetrics => vec![slot("more-metrics")],
        Row::Asset(i) => vec![slot("assets"), ordinal(i)],
        Row::AddAsset => vec![slot("assets"), slot("add")],
        Row::Reference(i) => vec![slot("references"), ordinal(i)],
        Row::AddReference => vec![slot("references"), slot("add")],
        Row::Tags => vec![slot("tags")],
        Row::Text(t) => vec![slot(match t {
            detail::TextField::Description => "description",
            detail::TextField::Risk => "risk",
            detail::TextField::Remediation => "remediation",
        })],
        Row::Evidence(i) => vec![slot("evidence"), ordinal(i)],
    })
}

fn ordinal(i: usize) -> NodeKey {
    NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX))
}

/// The builder's working state: the resolve table as it grows.
pub(super) struct B {
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

impl B {
    /// `action` on node `id` under its keymap id and title.
    pub fn act(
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

    /// A Findings command on `id`.
    pub fn cmd(
        &mut self,
        id: NodeId,
        cmd: FindingsCmd,
        kind: ActionKind,
        agent: AgentExposure,
    ) -> NodeAction {
        self.act(id, Action::Findings(cmd), kind, agent)
    }
}

pub(super) const READ: AgentExposure = AgentExposure::Read;
pub(super) const NEVER: AgentExposure = AgentExposure::Never;

/// Findings' tree for this frame. `show_focus`: mark the focused pane's
/// node `FOCUSED` (the dispatcher always does; focus is logic, §8).
pub(crate) fn build(f: &Findings, show_focus: bool) -> FindingsTree {
    let mut b = B {
        resolve: Vec::new(),
    };
    let lens_id = Ids::lens();
    let mut lens = NodeSpec::new(
        slot("findings"),
        Role::Lens(Cow::Borrowed("findings")),
        TreeText::hexe("Findings"),
    )
    .context(ctx(Context::Findings));
    for cmd in [FindingsCmd::New, FindingsCmd::Export, FindingsCmd::Import] {
        lens = lens.action(b.cmd(lens_id, cmd, ActionKind::Secondary, NEVER));
    }
    // A dialog holds the keys; the panes keep their state but not focus.
    let pane_focus = (show_focus && f.transfer.is_none()).then(|| f.panes.focus());
    // On the left bar the list is the bar's (`side::entry`), not the lens's.
    if !f.on_bar {
        let at = super::side::region_id(false);
        let mut list = super::side::region(f, slot("list"), at, pane_focus == Some(LIST), &mut b);
        if f.rejected() > 0 {
            let id = at.child(&slot("rest"));
            list = list.child(super::side::rest(f, slot("rest"), id, &mut b));
        }
        lens = lens.child(list);
    }
    // One content at a time: the page, the rare fields, a whole message.
    if f.content == Content::Page {
        lens = lens.child(super::page::spec(f, pane_focus == Some(PAGE), &mut b));
    }
    if f.content == Content::Details {
        lens = lens.child(detail_pane(f, pane_focus == Some(DETAIL), &mut b));
    }
    if f.content != Content::Page {
        lens = lens.child(viewer(f, pane_focus == Some(VIEWER), &mut b));
    }
    if let Some(t) = &f.transfer {
        lens = lens.child(transfer(t, show_focus, &mut b));
    }
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(lens);
    FindingsTree {
        spec: root,
        resolve: b.resolve,
    }
}

/// The Detail pane: the open finding's rows.
fn detail_pane(f: &Findings, focused: bool, b: &mut B) -> NodeSpec {
    let mut pane =
        node(slot("detail"), Role::Region, "Detail").context(ctx(Context::FindingDetail));
    let Some(o) = &f.open else {
        let text = if f.selected_id.is_some() {
            "Loading finding…"
        } else {
            "No finding selected"
        };
        let mut rows = node(slot("rows"), Role::List, "Rows")
            .context(ctx(Context::List))
            .state(NodeState::FOCUSABLE);
        if focused {
            rows = rows.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
        }
        rows =
            rows.child(node(slot("empty"), Role::Paragraph, "Empty").value(TreeText::hexe(text)));
        return pane.child(rows);
    };
    pane = pane.value(TreeText::hexe(format!(
        "{} · v{}{}",
        o.finding.label(),
        o.finding.version,
        if o.saving.is_some() {
            " · saving…"
        } else {
            ""
        }
    )));
    let all = f.detail_rows();
    let mut rows = node(slot("rows"), Role::List, "Rows")
        .context(ctx(Context::List))
        .count(Count {
            total: all.len() as u64,
            first_shown: 0,
        });
    let editing = matches!(f.input, Some(Input::Field(..)));
    rows = rows.state(if focused && !editing {
        NodeState::FOCUSABLE | NodeState::FOCUSED
    } else {
        NodeState::FOCUSABLE
    });
    // Rows of one group (assets, references, evidence) gather under it.
    let mut group: Option<NodeSpec> = None;
    for (i, row) in all.iter().enumerate() {
        let Some(path) = row_path(f, o, *row) else {
            continue;
        };
        let Some(id) = Ids::detail_row(f, *row) else {
            continue;
        };
        let mut n = detail_row(f, o, *row, id, b);
        if f.detail_row == i {
            n = n.state(NodeState::FOCUSABLE | NodeState::SELECTED);
        }
        if let Some(Input::Field(r, l)) = &f.input {
            if r == row {
                let mut input = node(slot("input"), Role::TextInput, "Edit")
                    .value(untrusted(l.text()))
                    .context(ctx(Context::TextInput));
                if focused {
                    input = input.state(NodeState::FOCUSED);
                }
                n = n.child(input);
            }
        }
        match path.as_slice() {
            [g, _] => {
                if group.as_ref().is_some_and(|x| &x.key != g) {
                    if let Some(done) = group.take() {
                        rows = rows.child(done);
                    }
                }
                let held = group.take().unwrap_or_else(|| {
                    let label = match g {
                        NodeKey::Slot(s) if s == "assets" => "Assets",
                        NodeKey::Slot(s) if s == "references" => "References",
                        _ => "Evidence",
                    };
                    NodeSpec::new(g.clone(), Role::Group, TreeText::hexe(label))
                });
                group = Some(held.child(n));
            }
            _ => {
                if let Some(done) = group.take() {
                    rows = rows.child(done);
                }
                rows = rows.child(n);
            }
        }
    }
    if let Some(done) = group.take() {
        rows = rows.child(done);
    }
    pane.child(rows)
}

/// One detail row: its label, its value and its controls.
fn detail_row(f: &Findings, o: &Open, row: Row, id: NodeId, b: &mut B) -> NodeSpec {
    let d = &o.draft;
    let key = row_path(f, o, row)
        .and_then(|p| p.last().cloned())
        .unwrap_or_else(|| slot("row"));
    let item = |label: &'static str| {
        NodeSpec::new(key.clone(), Role::ListItem, TreeText::hexe(label))
            .state(NodeState::FOCUSABLE)
    };
    match row {
        Row::Notice => item("Notice").value(TreeText::hexe(o.notice.clone().unwrap_or_default())),
        Row::MoreDuplicates => {
            let n = f
                .hints
                .get(&o.finding.id)
                .map_or(0, |h| h.len().saturating_sub(detail::SHOWN_HINTS));
            item("More duplicates")
                .value(TreeText::hexe(n.to_string()))
                .child(node(slot("list"), Role::Button, "List them").action(b.cmd(
                    id.child(&slot("list")),
                    FindingsCmd::ListDuplicates,
                    ActionKind::Primary,
                    READ,
                )))
        }
        Row::Duplicate(i) => {
            let Some(h) = f.hints.get(&o.finding.id).and_then(|h| h.get(i)) else {
                return item("Possible duplicate");
            };
            let mut n = item("Possible duplicate").value(TreeText::hexe(format!(
                "F-{} ({})",
                h.seq,
                super::render::duplicate_reason(&h.reason)
            )));
            n.description = Some(untrusted(&h.title));
            let links = [
                ("open", "Open", FindingsCmd::Open(h.seq), READ),
                ("merge", "Merge", FindingsCmd::MergeInto(h.seq), NEVER),
                (
                    "dismiss",
                    "Dismiss",
                    FindingsCmd::DismissDuplicate(h.seq),
                    NEVER,
                ),
            ];
            for (k, label, cmd, agent) in links {
                n = n.child(node(slot(k), Role::Button, label).action(b.cmd(
                    id.child(&slot(k)),
                    cmd,
                    ActionKind::Primary,
                    agent,
                )));
            }
            n
        }
        Row::Title => item("Title").value(untrusted(&d.title)),
        Row::Status => {
            let mut n = item("Status").value(TreeText::hexe(status_word(d.status)));
            for s in Status::ALL {
                let k = slot(actions::status_chip(s));
                let mut c = NodeSpec::new(k.clone(), Role::Button, TreeText::hexe(status_word(s)))
                    .action(b.cmd(
                        id.child(&k),
                        FindingsCmd::SetStatus(s),
                        ActionKind::Primary,
                        NEVER,
                    ));
                if s == d.status {
                    c = c.state(NodeState::SELECTED);
                }
                n = n.child(c);
            }
            n
        }
        Row::Severity => {
            if let Some(c) = &d.cvss {
                return item("Severity").value(TreeText::hexe(format!(
                    "follows CVSS ({})",
                    c.severity().label()
                )));
            }
            let mut n = item("Severity").value(TreeText::hexe(d.severity.label()));
            for s in Severity::ALL {
                let k = slot(actions::severity_chip(s));
                let mut c = NodeSpec::new(k.clone(), Role::Button, TreeText::hexe(s.label()))
                    .action(b.cmd(
                        id.child(&k),
                        FindingsCmd::SetSeverity(s),
                        ActionKind::Primary,
                        NEVER,
                    ));
                if s == d.severity {
                    c = c.state(NodeState::SELECTED);
                }
                n = n.child(c);
            }
            n
        }
        Row::Cvss => {
            let n = item("CVSS 4.0");
            match &d.cvss {
                Some(c) => {
                    let n = n.value(TreeText::hexe(format!(
                        "{:.1} {} {}",
                        c.score(),
                        c.severity().label(),
                        c.vector()
                    )));
                    if f.cvss_open {
                        n.state(NodeState::FOCUSABLE | NodeState::EXPANDED)
                    } else {
                        n.state(NodeState::FOCUSABLE | NodeState::COLLAPSED)
                    }
                }
                None => n.value(TreeText::hexe("not set")),
            }
        }
        Row::Metric(i) => {
            let (Some(def), Some(c)) = (detail::metric_def(i), f.shown_cvss()) else {
                return item("Metric");
            };
            let at = detail::value_index(c, def);
            let mut n = NodeSpec::new(key.clone(), Role::ListItem, TreeText::hexe(def.name))
                .state(NodeState::FOCUSABLE)
                .value(TreeText::hexe(def.values.get(at).map_or("", |v| v.1)));
            let metric = u8::try_from(i).unwrap_or(u8::MAX);
            for (v, (k, name)) in def.values.iter().enumerate() {
                let k = slot(k);
                let mut c =
                    NodeSpec::new(k.clone(), Role::Button, TreeText::hexe(*name)).action(b.cmd(
                        id.child(&k),
                        FindingsCmd::CvssSet {
                            metric,
                            value: u8::try_from(v).unwrap_or(u8::MAX),
                        },
                        ActionKind::Primary,
                        NEVER,
                    ));
                if v == at {
                    c = c.state(NodeState::SELECTED);
                }
                n = n.child(c);
            }
            n
        }
        Row::MoreMetrics => {
            let n = item("More metrics");
            if f.cvss_more {
                n.state(NodeState::FOCUSABLE | NodeState::EXPANDED)
            } else {
                n.state(NodeState::FOCUSABLE | NodeState::COLLAPSED)
            }
        }
        Row::Asset(i) => item("Asset").value(untrusted(
            &d.assets.get(i).map(detail::asset_text).unwrap_or_default(),
        )),
        Row::AddAsset => item("Add asset"),
        Row::Reference(i) => item("Reference").value(untrusted(
            &d.references
                .get(i)
                .map(ToString::to_string)
                .unwrap_or_default(),
        )),
        Row::AddReference => item("Add reference"),
        Row::Tags => {
            if d.tags.is_empty() {
                item("Tags")
            } else {
                item("Tags").value(untrusted(&detail::tags_text(&d.tags)))
            }
        }
        Row::Text(t) => {
            let text = t.get(d);
            let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            let mut n = item(t.label());
            if !first.is_empty() {
                n = n.value(untrusted(first)).count(Count {
                    total: text.lines().count() as u64,
                    first_shown: 0,
                });
            }
            n
        }
        Row::Evidence(i) => match o.evidence.as_ref().and_then(|e| e.get(i)) {
            Some(ev) => item("Evidence").value(untrusted(&evidence_line(ev, i, &f.blobs))),
            None => item("Evidence"),
        },
    }
}

/// The Viewer: the Markdown text or the evidence item open, and an
/// exchange's Request | Response switch.
fn viewer(f: &Findings, focused: bool, b: &mut B) -> NodeSpec {
    let mut pane = node(slot("viewer"), Role::Region, "Viewer").context(ctx(Context::Editor));
    if focused {
        pane = pane.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
    } else {
        pane = pane.state(NodeState::FOCUSABLE);
    }
    let first_line = || {
        f.viewer.ed().and_then(|ed| {
            // A summary only (§12, O8): the first line and the line count.
            let bytes = ed.message().as_bytes();
            let text = String::from_utf8_lossy(bytes.get(..bytes.len().min(64 * 1024))?);
            let first = text.lines().find(|l| !l.trim().is_empty())?.to_owned();
            let lines = bytes.iter().filter(|b| **b == b'\n').count() as u64 + 1;
            Some((first, lines))
        })
    };
    match f.viewer.shown {
        Some(Shown::Text(t)) => {
            let mut n = node(slot("text"), Role::MultilineTextInput, t.label());
            if f.viewer.dirty {
                n.description = Some(TreeText::hexe("unsaved"));
            }
            if let Some((first, lines)) = first_line() {
                n = n.value(untrusted(&first)).count(Count {
                    total: lines,
                    first_shown: 0,
                });
            }
            n = n.action(b.cmd(
                Ids::viewer().child(&slot("text")),
                FindingsCmd::Save,
                ActionKind::Secondary,
                NEVER,
            ));
            pane = pane.child(n);
        }
        Some(Shown::Evidence(i, side)) => {
            let ev = f
                .open
                .as_ref()
                .and_then(|o| o.evidence.as_ref())
                .and_then(|e| e.get(i));
            let label = match ev.map(|e| &e.kind) {
                Some(EvidenceKind::Exchange(_)) => match side {
                    Side::Request => "Request",
                    Side::Response => "Response",
                },
                Some(EvidenceKind::Note { .. }) => "Note",
                Some(EvidenceKind::Attachment { .. }) => "Attachment",
                Some(EvidenceKind::JobRun { .. }) => "Job",
                None => "Evidence",
            };
            if let Some(EvidenceKind::Exchange(x)) = ev.map(|e| &e.kind) {
                let mut tabs = node(slot("side"), Role::TabList, "Side");
                let mut sides = vec![(Side::Request, "Request", FindingsCmd::ViewPrev)];
                if x.response.is_some() {
                    sides.push((Side::Response, "Response", FindingsCmd::ViewNext));
                }
                for (s, l, cmd) in sides {
                    let key = slot(match s {
                        Side::Request => "request",
                        Side::Response => "response",
                    });
                    let mut tab = node(key, Role::Tab, l).action(b.cmd(
                        Ids::side(s),
                        cmd,
                        ActionKind::Primary,
                        READ,
                    ));
                    if s == side {
                        tab = tab.state(NodeState::SELECTED);
                    }
                    tabs = tabs.child(tab);
                }
                pane = pane.child(tabs);
            }
            let mut n = match &f.viewer.pane {
                // An exchange side: the message role's node (its summary
                // as the value, the view switch, the exchange verbs).
                Some(p) => message::spec(
                    p,
                    slot("evidence"),
                    label,
                    Ids::evidence(),
                    focused,
                    &f.exchange(),
                    &mut b.resolve,
                ),
                None => node(slot("evidence"), Role::Document, label).state(NodeState::READ_ONLY),
            };
            n.description = Some(TreeText::hexe(format!("Evidence {}", i + 1)));
            if f.viewer.pane.is_some() {
                pane = pane.child(n);
                return pane;
            }
            if let Some((first, lines)) = first_line() {
                n = n.value(untrusted(&first)).count(Count {
                    total: lines,
                    first_shown: 0,
                });
            }
            pane = pane.child(n);
        }
        None => {
            pane = pane.child(
                node(slot("empty"), Role::Paragraph, "Empty").value(TreeText::hexe("Nothing open")),
            );
        }
    }
    pane
}

/// The export / import dialog: its rows as fields, its buttons.
fn transfer(t: &TransferForm, show_focus: bool, b: &mut B) -> NodeSpec {
    // Every key of the dialog reads as text input first (the path takes
    // typing whichever row has focus), as the dialog's chain always was.
    let mut d = node(slot("transfer"), Role::Dialog, t.title()).context(ctx(Context::TextInput));
    d = d.state(if show_focus {
        NodeState::MODAL | NodeState::FOCUSED
    } else {
        NodeState::MODAL
    });
    let pick = |field: Field, value: usize| {
        Action::Findings(FindingsCmd::TransferPick {
            field: field.index(),
            value: u8::try_from(value).unwrap_or(u8::MAX),
        })
    };
    for field in t.rows() {
        let row_id = Ids::dialog().child(&slot(field_slot(*field)));
        let focused = t.focus == *field;
        let mut row = match field {
            Field::Format | Field::Scope => node(
                slot(field_slot(*field)),
                Role::Field(hexe_core::field::FieldKind::Choice {
                    choices: Vec::new(),
                    default: String::new(),
                }),
                if *field == Field::Format {
                    "Format"
                } else {
                    "Findings"
                },
            ),
            Field::Statuses => node(slot("statuses"), Role::Group, "Status"),
            Field::Bytes | Field::Redact => node(
                slot(field_slot(*field)),
                Role::Field(hexe_core::field::FieldKind::Bool { default: false }),
                if *field == Field::Bytes {
                    "Evidence"
                } else {
                    "Redact"
                },
            ),
            // Rule 12: a path input is a `Field(Path)` that completes on
            // Tab, like every other path field (its completion is wired
            // below, next to the row's own click action).
            Field::Path => node(slot("path"), PATH, "Path"),
        };
        if focused {
            row = row.state(NodeState::FOCUSABLE | NodeState::SELECTED);
        } else {
            row = row.state(NodeState::FOCUSABLE);
        }
        match field {
            Field::Format => {
                row = row.value(TreeText::hexe(t.format.label()));
                for (v, x) in ExportFormat::ALL.iter().enumerate() {
                    let k = owned(pick_slot(t, *field, v));
                    let mut c =
                        NodeSpec::new(k.clone(), Role::ListBoxOption, TreeText::hexe(x.label()))
                            .action(b.act(
                                row_id.child(&k),
                                pick(*field, v),
                                ActionKind::Primary,
                                NEVER,
                            ));
                    if *x == t.format {
                        c = c.state(NodeState::SELECTED);
                    }
                    row = row.child(c);
                }
            }
            Field::Scope => {
                for (v, s) in Scope::ALL.iter().enumerate() {
                    let k = owned(pick_slot(t, *field, v));
                    let label = match s {
                        Scope::All => "All",
                        Scope::Filtered => "Filtered",
                        Scope::Selected => "Selected",
                    };
                    let count = match s {
                        Scope::All => t.counts.0.map(|c| c.to_string()),
                        Scope::Filtered => t.counts.1.map(|c| c.to_string()),
                        Scope::Selected => t.selected.map(|s| format!("F-{s}")),
                    };
                    let mut c =
                        NodeSpec::new(k.clone(), Role::ListBoxOption, TreeText::hexe(label))
                            .action(b.act(
                                row_id.child(&k),
                                pick(*field, v),
                                ActionKind::Primary,
                                NEVER,
                            ));
                    if let Some(n) = count {
                        c = c.value(TreeText::hexe(n));
                    }
                    if *s == t.scope {
                        c = c.state(NodeState::SELECTED);
                    }
                    if !t.scope_ok(*s) {
                        c = c.state(NodeState::DISABLED);
                    }
                    row = row.child(c);
                }
            }
            Field::Statuses => {
                for (v, (s, on)) in Status::ALL.iter().zip(t.statuses).enumerate() {
                    let k = owned(pick_slot(t, *field, v));
                    let mut c =
                        NodeSpec::new(k.clone(), Role::CheckBox, TreeText::hexe(status_word(*s)))
                            .action(b.act(
                                row_id.child(&k),
                                pick(*field, v),
                                ActionKind::Primary,
                                NEVER,
                            ));
                    if on {
                        c = c.state(NodeState::SELECTED);
                    }
                    row = row.child(c);
                }
            }
            Field::Bytes | Field::Redact => {
                let on = if *field == Field::Bytes {
                    t.include_bytes
                } else {
                    t.redact
                };
                let action = pick(*field, 0);
                row = row
                    .value(TreeText::hexe(if on { "on" } else { "off" }))
                    .action(b.act(row_id, action.clone(), ActionKind::Primary, NEVER));
                // Rule 12: the shared toggle name next to the tool's own id.
                row = with_toggle(row, row_id, &action, &mut b.resolve);
            }
            Field::Path => {
                // The user's own text.
                row = row.value(untrusted(t.path.text())).action(b.act(
                    row_id,
                    pick(*field, 0),
                    ActionKind::Primary,
                    NEVER,
                ));
                // Rule 12: Tab completes the path (the one place a path
                // field gets it); the last completion's names are its note.
                row = with_complete(row, row_id, &mut b.resolve);
                row = with_note(row, t.path_complete.note(t.path.text()));
            }
        }
        d = d.child(row);
    }
    if let Some(e) = &t.error {
        // An engine error may quote the path or a file's content.
        d = d.child(node(slot("error"), Role::Alert, "Error").value(untrusted(e)));
    } else if t.waiting.is_some() {
        d = d.child(
            node(slot("waiting"), Role::Status, "Waiting").value(TreeText::hexe(match t.kind {
                TransferKind::Export => "Exporting…",
                TransferKind::Import => "Importing…",
            })),
        );
    }
    let verb = match t.kind {
        TransferKind::Export => "Export",
        TransferKind::Import => "Import",
    };
    let buttons = node(slot("buttons"), Role::Toolbar, "Buttons")
        .child(node(slot("submit"), Role::Button, verb).action(b.act(
            Ids::dialog_button("submit"),
            Action::Confirm,
            ActionKind::Primary,
            NEVER,
        )))
        .child(node(slot("cancel"), Role::Button, "Cancel").action(b.act(
            Ids::dialog_button("cancel"),
            Action::Cancel,
            ActionKind::Secondary,
            NEVER,
        )));
    d.child(buttons)
}

/// Findings' tree in the snapshot format, from the app's state (captures,
/// `docs/arch/semantic-tree.md` §15).
#[cfg(test)]
pub(crate) fn snapshot_of(state: &crate::app::AppState) -> Option<String> {
    let f = state
        .tools
        .get(crate::tools::ToolId::Findings.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Findings>())?;
    let built = build(f, true);
    Some(crate::tree::snapshot(
        &crate::tree::TreeBuilder::new().build(built.spec),
    ))
}
