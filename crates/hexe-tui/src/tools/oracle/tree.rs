//! Signals › oracle as a semantic tree (ST5, `docs/arch/semantic-tree.md`
//! §16 WP-T5, schema in `docs/ux/oracle.md` §20): a pure
//! function of the Oracle tool's state. Under the window root sits
//! `Lens(signals)`, and under it the payload bar, then either the
//! Interactions view (filter chips, the `N new ↓` badge, the table, the
//! interaction with its Request | Response tabs), the Payloads view (its
//! field and table) or, while Oracle is off, one notice region.
//!
//! The same builder makes the dispatcher's tree ([`lens_tree`]: the last
//! frame's windows, nothing hidden) and the frame's ([`build`] with the
//! windows and the columns the frame draws), so the drawing reads its
//! titles, headings, cells and controls from the nodes and places each
//! click region as its node.
//!
//! **Chain.** The focus path's contexts are the pane chain exactly (pinned
//! in the tests): the table `list` → `interactions` → `oracle`, the
//! interaction `editor` → `oracle`, the payloads `list` → `payloads` →
//! `oracle` (`text_input` first while the field is open), off `oracle`.
//!
//! **Keys.** No core `NodeKey` names an interaction or a payload, so their
//! rows are slots spelled from the domain ids (`interaction-<seq>`,
//! `payload-<id>`).
//!
//! **Origins (§12).** What a callback carried (detail line, client
//! address, custom data) is the target's; nothing here is offered to
//! agents ([`crate::shell::tree::exposure`] is `Never` for every Oracle
//! action: they copy, filter or poll).

use std::borrow::Cow;

use hexe_core::oast::{InteractionKind, InteractionSummary, OastSeq, PayloadId};
use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, Count, NodeAction, NodeId, NodeKey,
    NodeSpec, NodeState, Role, TreeText,
};

use super::render::Col;
use super::table::KINDS;
use super::text::{self, clean};
use super::{protocol_word, FieldKind, Oracle, Part, View, DETAIL, TABLE};
use crate::action::{Action, OastCmd};
use crate::keymap::Context;
use crate::ui::roles::message;

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

/// Every interaction column, in display order.
pub(super) const COLS: [Col; 8] = [
    Col::Seq,
    Col::Utc,
    Col::Type,
    Col::Payload,
    Col::Custom,
    Col::Ip,
    Col::Detail,
    Col::Note,
];

/// A column's node key.
pub(super) fn col_key(c: Col) -> &'static str {
    match c {
        Col::Seq => "seq",
        Col::Utc => "utc",
        Col::Type => "type",
        Col::Payload => "payload",
        Col::Custom => "custom",
        Col::Ip => "ip",
        Col::Detail => "detail",
        Col::Note => "note",
    }
}

/// The payload table's columns: key, heading.
pub(super) const PAYLOAD_COLS: [(&str, &str); 5] = [
    ("utc", "UTC"),
    ("payload", "Payload"),
    ("custom", "Custom"),
    ("note", "Note"),
    ("hits", "Hits"),
];

/// What a frame lays out (the dispatcher's tree has no layout).
#[derive(Debug, Clone, Default)]
pub(super) struct Layout {
    /// A frame's layout (`false`: the dispatcher's, nothing hidden).
    pub laid: bool,
    /// The payload bar is drawn.
    pub bar: bool,
    /// The interaction columns drawn (`None`: every column).
    pub cols: Option<Vec<Col>>,
    /// The payload table's note column is drawn.
    pub note: bool,
}

/// The rows each table shows: `(first, how many)`.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Windows {
    pub interactions: (usize, usize),
    pub payloads: (usize, usize),
}

/// Node ids the drawing places.
pub(super) struct Ids;

impl Ids {
    pub fn lens() -> NodeId {
        NodeId::root(&crate::dispatch::root_key()).child(&slot("signals"))
    }
    pub fn off() -> NodeId {
        Self::lens().child(&slot("off"))
    }
    pub fn bar() -> NodeId {
        Self::lens().child(&slot("bar"))
    }
    pub fn copy() -> NodeId {
        Self::bar().child(&slot("copy"))
    }
    pub fn interactions() -> NodeId {
        Self::lens().child(&slot("interactions"))
    }
    pub fn chips() -> NodeId {
        Self::interactions().child(&slot("filters"))
    }
    pub fn badge() -> NodeId {
        Self::interactions().child(&slot("newest"))
    }
    pub fn table() -> NodeId {
        Self::interactions().child(&slot("table"))
    }
    pub fn detail() -> NodeId {
        Self::lens().child(&slot("interaction"))
    }
    pub fn part(part: Part) -> NodeId {
        Self::detail()
            .child(&slot("parts"))
            .child(&slot(match part {
                Part::Request => "request",
                Part::Response => "response",
            }))
    }
    pub fn payloads() -> NodeId {
        Self::lens().child(&slot("payloads"))
    }
    pub fn payload_table() -> NodeId {
        Self::payloads().child(&slot("table"))
    }
}

fn interaction_key(seq: OastSeq) -> NodeKey {
    NodeKey::Slot(Cow::Owned(format!("interaction-{}", seq.0)))
}

fn payload_key(id: &PayloadId) -> NodeKey {
    NodeKey::Slot(Cow::Owned(format!("payload-{}", id.as_str())))
}

/// The tree and its resolve table.
pub(super) struct Built {
    pub spec: NodeSpec,
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

/// The node action for `action` on node `id`, recorded in `resolve`.
fn act(resolve: &mut Vec<(NodeId, ActionName, Action)>, id: NodeId, action: Action) -> NodeAction {
    let name = action.id();
    let a = NodeAction::new(name, action.title(), ActionKind::Primary)
        .agent(crate::shell::tree::exposure(&action));
    resolve.push((id, ActionName::new(name), action));
    a
}

/// The interactions pane's drawn title.
fn table_title(t: &Oracle) -> String {
    match (t.table.matched(), t.table.total()) {
        (Some(m), Some(n)) if t.table.filter().active() => format!("Interactions · {m} of {n}"),
        (_, Some(n)) => format!("Interactions · {n}"),
        _ => "Interactions".to_owned(),
    }
}

/// The interaction pane's drawn title.
fn detail_title(t: &Oracle) -> String {
    if let Some(l) = &t.detail.loaded {
        return format!(
            "Interaction #{} · {}",
            l.record.seq.0,
            protocol_word(&l.record.interaction)
        );
    }
    match t
        .detail
        .seq
        .and_then(|s| t.table.rows().iter().find(|r| r.seq == s))
    {
        Some(r) => format!("Interaction #{} · {}", r.seq.0, r.kind),
        None => "Interaction".to_owned(),
    }
}

/// The payloads pane's drawn title.
fn payloads_title(t: &Oracle) -> String {
    if t.payloads.more {
        format!("Payloads · newest {}", t.payloads.rows.len())
    } else {
        format!("Payloads · {}", t.payloads.rows.len())
    }
}

/// Interaction `row`'s value in column `c`: the target's text marked as
/// such, HEXE's own (`—`, numbers, times) not.
fn cell(t: &Oracle, row: &InteractionSummary, c: Col, dates: bool) -> TreeText {
    match c {
        Col::Seq => TreeText::hexe(row.seq.0.to_string()),
        Col::Utc => TreeText::hexe(if dates {
            text::date_clock(row.received_at)
        } else {
            text::clock(row.received_at)
        }),
        Col::Type => TreeText::hexe(row.kind.to_string()),
        Col::Payload => TreeText::hexe(text::tail(row.payload_id.as_str(), 8)),
        Col::Custom => match &row.custom_data {
            Some(c) => TreeText::target(clean(c)),
            None => TreeText::hexe("—"),
        },
        Col::Ip => TreeText::target(row.client_ip.to_string()),
        Col::Detail => TreeText::target(clean(&row.detail)),
        Col::Note => TreeText::hexe(
            t.notes
                .get(&row.payload_id)
                .map(|n| clean(n))
                .unwrap_or_default(),
        ),
    }
}

/// Builds the Oracle tree. `show_focus`: mark the focused pane's node
/// `FOCUSED` (the dispatcher always does; an overlay hides the mark only).
pub(super) fn build(t: &Oracle, w: Windows, layout: &Layout, show_focus: bool) -> Built {
    let mut resolve = Vec::new();
    let mut lens = NodeSpec::new(
        slot("signals"),
        Role::Lens(Cow::Borrowed("signals")),
        TreeText::hexe("Signals"),
    )
    .value(TreeText::hexe("oracle"))
    .context(ctx(Context::Oracle));
    if t.is_off() {
        let mut off = NodeSpec::new(slot("off"), Role::Region, TreeText::hexe("Oracle"))
            .value(TreeText::hexe("Oracle is off"))
            .state(NodeState::FOCUSABLE);
        if show_focus {
            off = off.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
        }
        return Built {
            spec: lens.child(off),
            resolve,
        };
    }

    // The payload bar: the last payload copied and `[ Copy new ]`.
    let mut bar = NodeSpec::new(slot("bar"), Role::Toolbar, TreeText::hexe("Payload"));
    let mut last = NodeSpec::new(slot("last"), Role::Label, TreeText::hexe("Payload"));
    if let Some(p) = &t.last_copied {
        last = last.value(TreeText::hexe(clean(p)));
    }
    bar = bar.child(last).child(
        NodeSpec::new(slot("copy"), Role::Button, TreeText::hexe("Copy new")).action(act(
            &mut resolve,
            Ids::copy(),
            Action::Oast(OastCmd::CopyPayload),
        )),
    );
    if layout.laid && !layout.bar {
        bar = bar.state(NodeState::HIDDEN);
    }
    lens = lens.child(bar);

    let focus = t.focus();
    let on = |pane: usize| show_focus && focus == pane;
    match t.view {
        View::Interactions => {
            lens = lens
                .child(interactions(t, w, layout, on(TABLE), &mut resolve))
                .child(detail(t, on(DETAIL), &mut resolve));
        }
        View::Payloads => lens = lens.child(payloads(t, w, layout, show_focus)),
    }
    Built {
        spec: lens,
        resolve,
    }
}

fn interactions(
    t: &Oracle,
    w: Windows,
    layout: &Layout,
    focused: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    // The filter chips: a check box per kind, the payload chip, `clear`.
    let filter = t.table.filter();
    let mut chips = NodeSpec::new(slot("filters"), Role::Toolbar, TreeText::hexe("Filters"));
    for kind in KINDS {
        let (key, label) = match kind {
            InteractionKind::Dns => ("dns", "dns"),
            InteractionKind::Http => ("http", "http"),
            InteractionKind::Smtp => ("smtp", "smtp"),
        };
        let mut chip = NodeSpec::new(slot(key), Role::CheckBox, TreeText::hexe(label)).action(act(
            resolve,
            Ids::chips().child(&slot(key)),
            Action::Oast(OastCmd::FilterKind(kind)),
        ));
        if filter.has_kind(kind) {
            chip = chip.state(NodeState::SELECTED);
        }
        chips = chips.child(chip);
    }
    let (label, action, on) = match &filter.payload {
        Some(p) => (
            format!("payload:{}", text::tail(p.as_str(), 8)),
            OastCmd::FilterPayload,
            true,
        ),
        None => ("payload:all".to_owned(), OastCmd::ShowPayloads, false),
    };
    let mut chip = NodeSpec::new(slot("payload"), Role::Button, TreeText::hexe(label)).action(act(
        resolve,
        Ids::chips().child(&slot("payload")),
        Action::Oast(action),
    ));
    if on {
        chip = chip.state(NodeState::SELECTED);
    }
    chips = chips.child(chip);
    if filter.active() {
        chips = chips.child(
            NodeSpec::new(slot("clear"), Role::Button, TreeText::hexe("clear")).action(act(
                resolve,
                Ids::chips().child(&slot("clear")),
                Action::Oast(OastCmd::FilterClear),
            )),
        );
    }
    let mut region = NodeSpec::new(
        slot("interactions"),
        Role::Region,
        TreeText::hexe("Interactions"),
    )
    .value(TreeText::hexe(table_title(t)))
    .context(ctx(Context::Interactions))
    .child(chips);
    let unseen = t.table.unseen();
    if unseen > 0 {
        region = region.child(
            NodeSpec::new(
                slot("newest"),
                Role::Button,
                TreeText::hexe(format!("{unseen} new ↓")),
            )
            .action(act(
                resolve,
                Ids::badge(),
                Action::Oast(OastCmd::SelectNewest),
            )),
        );
    }

    // The table: a header row whose sortable columns sort on click (again:
    // reverses), then the rows in the current sort order.
    let shown = |c: Col| layout.cols.as_ref().is_none_or(|v| v.contains(&c));
    let sort = t.table.sort();
    let columns: Vec<crate::ui::roles::table::HeaderColumn<'_>> = COLS
        .iter()
        .map(|c| crate::ui::roles::table::HeaderColumn {
            key: slot(col_key(*c)),
            label: c.header(),
            action: Col::SORTABLE
                .contains(c)
                .then_some(Action::Oast(OastCmd::SortBy(*c))),
            sort: (sort.column == *c).then_some(sort.dir),
            hidden: !shown(*c),
        })
        .collect();
    let header = crate::ui::roles::table::sort_header(
        Ids::table().child(&crate::ui::roles::table::header_key()),
        &columns,
        resolve,
        AgentExposure::Read,
    );
    let rows = t.table.rows();
    let mut table = NodeSpec::new(
        slot("table"),
        Role::Table,
        TreeText::hexe("Interaction list"),
    )
    .context(ctx(Context::List))
    .child(header);
    if !rows.is_empty() {
        table = table.count(Count {
            total: rows.len() as u64,
            first_shown: w.interactions.0 as u64,
        });
    }
    let dates = t.table.spans_days(t.now());
    let selected = t.table.selected();
    let mut row_focused = false;
    for row in rows.iter().skip(w.interactions.0).take(w.interactions.1) {
        let mut r = NodeSpec::new(
            interaction_key(row.seq),
            Role::Row,
            TreeText::hexe(format!("#{}", row.seq.0)),
        );
        if super::is_ns_minimisation(row) {
            r = r.description(TreeText::hexe("likely a resolver's NS lookup"));
        }
        if selected == Some(row.seq) {
            r = r.state(NodeState::SELECTED);
            if focused {
                r = r.state(NodeState::SELECTED | NodeState::FOCUSABLE | NodeState::FOCUSED);
                row_focused = true;
            }
        }
        for c in COLS {
            let mut n = NodeSpec::new(slot(col_key(c)), Role::Cell, TreeText::hexe(c.header()))
                .value(cell(t, row, c, dates));
            if !shown(c) {
                n = n.state(NodeState::HIDDEN);
            }
            r = r.child(n);
        }
        table = table.child(r);
    }
    let mut state = NodeState::FOCUSABLE;
    if focused && !row_focused {
        state |= NodeState::FOCUSED;
    }
    region.child(table.state(state))
}

fn detail(t: &Oracle, focused: bool, resolve: &mut Vec<(NodeId, ActionName, Action)>) -> NodeSpec {
    let mut region = NodeSpec::new(
        slot("interaction"),
        Role::Region,
        TreeText::hexe("Interaction"),
    )
    .value(TreeText::hexe(detail_title(t)));
    let loaded = t.detail.loaded.as_ref();
    if loaded.is_some_and(|l| l.record.interaction.kind == InteractionKind::Http) {
        let mut tabs = NodeSpec::new(slot("parts"), Role::TabList, TreeText::hexe("Part"));
        for (part, key, label, cmd) in [
            (Part::Request, "request", "Request", OastCmd::ViewPrev),
            (Part::Response, "response", "Response", OastCmd::ViewNext),
        ] {
            let mut tab = NodeSpec::new(slot(key), Role::Tab, TreeText::hexe(label)).action(act(
                resolve,
                Ids::part(part),
                Action::Oast(cmd),
            ));
            if t.detail.part == Some(part) {
                tab = tab.state(NodeState::SELECTED);
            }
            tabs = tabs.child(tab);
        }
        region = region.child(tabs);
    }
    let id = Ids::detail().child(&slot("message"));
    let mut doc = match t.detail.pane() {
        // The message role's node: the view switch and the verbs.
        // (Send to Recast runs Oracle's own: a named tab with its caution.)
        Some(pane) => message::spec(
            pane,
            slot("message"),
            "Message",
            id,
            focused,
            &t.exchange(),
            resolve,
        ),
        None => {
            let mut state = NodeState::FOCUSABLE | NodeState::READ_ONLY;
            if focused {
                state |= NodeState::FOCUSED;
            }
            NodeSpec::new(slot("message"), Role::Document, TreeText::hexe("Message"))
                .context(ctx(Context::Editor))
                .state(state)
        }
    };
    if let Some(l) = loaded {
        let i = &l.record.interaction;
        // Who called and when; the value is the role's summary.
        doc = doc.description(TreeText::target(format!(
            "from {} · {}",
            i.client_ip,
            text::clock(l.record.received_at)
        )));
    }
    region.child(doc)
}

fn payloads(t: &Oracle, w: Windows, layout: &Layout, show_focus: bool) -> NodeSpec {
    let mut header = NodeSpec::new(
        crate::ui::roles::table::header_key(),
        Role::Row,
        TreeText::hexe("Columns"),
    );
    let hidden = |key: &str| key == "note" && layout.laid && !layout.note;
    for (key, label) in PAYLOAD_COLS {
        let mut h = NodeSpec::new(slot(key), Role::ColumnHeader, TreeText::hexe(label));
        if hidden(key) {
            h = h.state(NodeState::HIDDEN);
        }
        header = header.child(h);
    }
    let rows = &t.payloads.rows;
    let mut table = NodeSpec::new(slot("table"), Role::Table, TreeText::hexe("Payload list"))
        .context(ctx(Context::List))
        .child(header);
    if t.payloads.loaded || !rows.is_empty() {
        table = table.count(Count {
            total: rows.len() as u64,
            first_shown: w.payloads.0 as u64,
        });
    }
    let now = t.now();
    let dates = rows.iter().any(|p| !text::same_day(p.record.created, now));
    let typing = t.field.is_some();
    let mut row_focused = false;
    for (i, p) in rows
        .iter()
        .enumerate()
        .skip(w.payloads.0)
        .take(w.payloads.1)
    {
        let rec = &p.record;
        let mut r = NodeSpec::new(
            payload_key(rec.payload.id()),
            Role::Row,
            TreeText::hexe(rec.payload.id().as_str().to_owned()),
        );
        if i == t.payloads.selected {
            r = r.state(NodeState::SELECTED);
            if show_focus && !typing {
                r = r.state(NodeState::SELECTED | NodeState::FOCUSABLE | NodeState::FOCUSED);
                row_focused = true;
            }
        }
        let values = [
            TreeText::hexe(if dates {
                text::date_clock(rec.created)
            } else {
                text::clock(rec.created)
            }),
            TreeText::hexe(rec.payload.to_string()),
            match rec.payload.custom_data() {
                Some(c) => TreeText::hexe(clean(c)),
                None => TreeText::hexe("—"),
            },
            TreeText::hexe(rec.note.as_deref().map(clean).unwrap_or_default()),
            TreeText::hexe(if p.hits == 0 {
                "—".to_owned()
            } else {
                p.hits.to_string()
            }),
        ];
        for ((key, label), value) in PAYLOAD_COLS.into_iter().zip(values) {
            let mut n = NodeSpec::new(slot(key), Role::Cell, TreeText::hexe(label)).value(value);
            if hidden(key) {
                n = n.state(NodeState::HIDDEN);
            }
            r = r.child(n);
        }
        table = table.child(r);
    }
    let mut state = NodeState::FOCUSABLE;
    if show_focus && !typing && !row_focused {
        state |= NodeState::FOCUSED;
    }
    table = table.state(state);
    if let Some(field) = &t.field {
        let (label, invalid) = match field.kind {
            FieldKind::Custom => ("Custom data", !field.valid()),
            FieldKind::Note(_) => ("Note", false),
        };
        let mut input = NodeSpec::new(slot("field"), Role::TextInput, TreeText::hexe(label))
            .value(TreeText::hexe(field.text.text().to_owned()))
            .context(ctx(Context::TextInput))
            .state(NodeState::FOCUSABLE);
        if show_focus {
            input = input.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
        }
        if invalid {
            input = input
                .state(NodeState::INVALID)
                .description(TreeText::hexe(text::CUSTOM_INVALID));
        }
        table = table.child(input);
    }
    NodeSpec::new(slot("payloads"), Role::Region, TreeText::hexe("Payloads"))
        .value(TreeText::hexe(payloads_title(t)))
        .context(ctx(Context::Payloads))
        .child(table)
}

/// The lens subtree for the dispatcher ([`crate::tools::ToolView::tree`]):
/// the last frame's windows, nothing hidden, focus as logic.
pub(super) fn lens_tree(t: &Oracle) -> crate::dispatch::LensTree {
    let w = Windows {
        interactions: (t.table.top(), t.table.view_rows()),
        payloads: (t.payloads.top, t.payloads.view_rows),
    };
    let built = build(t, w, &Layout::default(), true);
    crate::dispatch::LensTree {
        spec: built.spec,
        resolve: built.resolve,
    }
}
