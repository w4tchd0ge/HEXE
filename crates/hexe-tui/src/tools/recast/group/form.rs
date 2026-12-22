//! The `[ Group… ]` dialog as tree nodes and a form layout (QA-2777,
//! `docs/ux/recast.md` "Tree schema", §B.4): [`tree`] describes the open
//! dialog as a `Dialog` of `Field`s, lists, rows and button rows (with the
//! actions a press runs); [`layout`] places them in the Recast area as
//! [`crate::ui::roles::form`] draws them. Both read only the dialog's
//! working copy, the group problem and the key hint.
//!
//! Nothing here is agent-exposed (§12): the dialog changes what a group
//! cast sends.

use hexe_core::field::{FieldChoice, FieldKind};
use hexe_core::recast::{CaptureDef, CaptureWhere, GroupMode, TabId};
use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, Count, NodeAction, NodeId, NodeKey,
    NodeSpec, NodeState, Role, TreeText,
};
use ratatui::layout::Rect;

use super::{
    add_fields, note_rows, AddDialog, AddField, EditDialog, EditField, GroupDialog, RowStatus,
    DIALOG_MAX, EDIT_FIELDS,
};
use crate::action::{Action, DialogButton, DialogPress, GroupCmd};
use crate::keymap::Context;
use crate::tools::recast::display_text;
use crate::tools::recast::input::{LineInput, MAX_INPUT_CHARS};
use crate::ui::roles::field::with_toggle;
use crate::ui::roles::field::Look as FieldLook;
use crate::ui::roles::form::{Cue, Form, Look, Piece, Tone};
use crate::ui::roles::{Paint, PaintItem};
use crate::ui::{ellipsize, width};

/// The dialog's node key under `Place(recast)`.
pub(crate) const KEY: &str = "group-dialog";

/// Longest text kept as a node value (cells).
const VALUE_CELLS: u16 = 120;

/// The resolve table as the builder grows it.
type Resolve = Vec<(NodeId, ActionName, Action)>;

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn press(p: DialogPress) -> Action {
    Action::RecastGroup(GroupCmd::Press(p))
}

/// A target's (or the user's) text as a node value.
fn target(text: &str) -> TreeText {
    TreeText::target(display_text(text, VALUE_CELLS))
}

/// What press `p` does, as a node action's title.
fn title(p: DialogPress) -> &'static str {
    match p {
        DialogPress::Field(_) => "Edit",
        DialogPress::Row(_) => "Select",
        DialogPress::DropCapture(_) => "Remove capture",
        DialogPress::Swallow => "Nothing",
        DialogPress::Button(b) => match b {
            DialogButton::Add => "Add to the group",
            DialogButton::Done => "Apply the edits",
            DialogButton::RemoveItem => "Remove the item from the group",
            DialogButton::DeleteGroup => "Delete the group",
            DialogButton::Cancel => "Discard the edits",
            DialogButton::AddCapture => "New capture",
            DialogButton::SaveCapture => "Add the capture",
            DialogButton::CancelCapture => "Discard the capture",
            DialogButton::CycleMode => "Next mode",
            DialogButton::ToggleCookies | DialogButton::ToggleItemCookies => "Switch on or off",
            DialogButton::CycleWhere => "Next place",
        },
    }
}

/// Press `p` on node `id`, of `kind`; never an agent's (§12).
fn act(resolve: &mut Resolve, id: NodeId, p: DialogPress, kind: ActionKind) -> NodeAction {
    let action = press(p);
    let name = action.id();
    resolve.push((id, ActionName::new(name), action));
    NodeAction::new(name, title(p), kind).agent(AgentExposure::Never)
}

fn focused(on: bool) -> NodeState {
    if on {
        NodeState::FOCUSABLE | NodeState::FOCUSED
    } else {
        NodeState::FOCUSABLE
    }
}

/// A text field; while focused it holds the text input's keys.
fn text_field(key: &'static str, label: &'static str, input: &LineInput, on: bool) -> NodeSpec {
    let mut f = NodeSpec::new(
        slot(key),
        Role::Field(FieldKind::Text {
            max: MAX_INPUT_CHARS,
            default: String::new(),
            hint: String::new(),
        }),
        TreeText::hexe(label),
    )
    .value(target(input.text()))
    .state(focused(on));
    if on {
        f = f.context(ContextName::new(Context::TextInput.name()));
    }
    f
}

fn choice<T: Copy>(all: &[T], label: fn(T) -> &'static str, now: T) -> FieldKind {
    FieldKind::Choice {
        choices: all
            .iter()
            .map(|c| FieldChoice {
                value: label(*c).to_owned(),
                label: label(*c).to_owned(),
            })
            .collect(),
        default: label(now).to_owned(),
    }
}

fn mode_field(mode: GroupMode, on: bool) -> NodeSpec {
    NodeSpec::new(
        slot("mode"),
        Role::Field(choice(&GroupMode::ALL, GroupMode::label, mode)),
        TreeText::hexe("Mode"),
    )
    .value(TreeText::hexe(mode.label()))
    .state(focused(on))
}

fn switch(key: &'static str, label: &'static str, on: bool, focus: bool) -> NodeSpec {
    NodeSpec::new(
        slot(key),
        Role::Field(FieldKind::Bool { default: false }),
        TreeText::hexe(label),
    )
    .value(TreeText::hexe(if on { "on" } else { "off" }))
    .state(focused(focus))
}

fn button(
    resolve: &mut Resolve,
    bar: NodeId,
    key: &'static str,
    label: &'static str,
    b: DialogButton,
    kind: ActionKind,
    on: bool,
) -> NodeSpec {
    NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label))
        .state(focused(on))
        .action(act(
            resolve,
            bar.child(&slot(key)),
            DialogPress::Button(b),
            kind,
        ))
}

/// The mode's note, one `Paragraph` per ` · `-joined part (the layout
/// puts parts that share a row on the row's first); `None` without one.
fn note(mode: GroupMode) -> Option<NodeSpec> {
    mode.note()?;
    let mut g = NodeSpec::new(slot("note"), Role::Group, TreeText::hexe("Mode note"));
    for (i, part) in mode.note().unwrap_or_default().split(" · ").enumerate() {
        if part.is_empty() {
            continue;
        }
        g = g.child(NodeSpec::new(
            NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX)),
            Role::Paragraph,
            TreeText::hexe(part),
        ));
    }
    Some(g)
}

/// The open dialog `d` as a `MODAL` `Dialog` node keyed [`KEY`] under
/// `place`, its presses pushed to `resolve`. `problem` is the edit
/// dialog's mode or order problem (QA-1920).
pub(crate) fn tree(
    d: &GroupDialog,
    problem: Option<&(TabId, String)>,
    place: NodeId,
    resolve: &mut Resolve,
) -> NodeSpec {
    let id = place.child(&slot(KEY));
    let mut n = NodeSpec::new(slot(KEY), Role::Dialog, TreeText::hexe("Group"))
        .state(NodeState::MODAL | NodeState::FOCUSED);
    // A typed field holds the text input's keys; anything else the
    // dialog's own.
    if !d.typing() {
        n = n.context(ContextName::new(Context::RecastGroup.name()));
    }
    match d {
        GroupDialog::Add(a) => add_tree(a, n, id, resolve),
        GroupDialog::Edit(e) => edit_tree(e, problem, n, id, resolve),
    }
}

fn add_tree(a: &AddDialog, mut n: NodeSpec, id: NodeId, resolve: &mut Resolve) -> NodeSpec {
    let fields = add_fields(a);
    let fi = |f: AddField| fields.iter().position(|x| *x == f).unwrap_or(0);
    let new = a.choice >= a.groups.len();
    let chosen = a
        .groups
        .get(a.choice)
        .map(|(_, name)| target(name))
        .unwrap_or_else(|| TreeText::hexe("New group…"));
    let names: Vec<String> = a.groups.iter().map(|(_, n)| n.clone()).collect();
    let to_id = id.child(&slot("add-to"));
    let mut to = NodeSpec::new(
        slot("add-to"),
        Role::Field(FieldKind::Choice {
            choices: names
                .iter()
                .chain(std::iter::once(&"New group…".to_owned()))
                .map(|n| FieldChoice {
                    value: n.clone(),
                    label: n.clone(),
                })
                .collect(),
            default: chosen.text.clone(),
        }),
        TreeText::hexe("Add to"),
    )
    .value(chosen)
    .state(focused(a.focus == AddField::Choice));
    to.description = Some(TreeText::target(display_text(&a.what, VALUE_CELLS)));
    for (i, name) in names.iter().enumerate() {
        let key = NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX));
        let state = if i == a.choice {
            NodeState::SELECTED
        } else {
            NodeState::EMPTY
        };
        to = to.child(
            NodeSpec::new(key.clone(), Role::ListBoxOption, TreeText::hexe("Group"))
                .value(target(name))
                .state(state)
                .action(act(
                    resolve,
                    to_id.child(&key),
                    DialogPress::Row(i),
                    ActionKind::Primary,
                )),
        );
    }
    to = to.child(
        NodeSpec::new(
            slot("new"),
            Role::ListBoxOption,
            TreeText::hexe("New group…"),
        )
        .state(if new {
            NodeState::SELECTED
        } else {
            NodeState::EMPTY
        })
        .action(act(
            resolve,
            to_id.child(&slot("new")),
            DialogPress::Row(a.groups.len()),
            ActionKind::Primary,
        )),
    );
    n = n.child(to);
    if new {
        n = n.child(
            text_field("name", "Name", &a.name, a.focus == AddField::Name).action(act(
                resolve,
                id.child(&slot("name")),
                DialogPress::Field(fi(AddField::Name)),
                ActionKind::Primary,
            )),
        );
        n = n.child(mode_field(a.mode, a.focus == AddField::Mode).action(act(
            resolve,
            id.child(&slot("mode")),
            DialogPress::Button(DialogButton::CycleMode),
            ActionKind::Primary,
        )));
        if let Some(note) = note(a.mode) {
            n = n.child(note);
        }
    }
    if a.moving > 0 {
        n = n.child(NodeSpec::new(
            slot("moving"),
            Role::Status,
            TreeText::hexe(moving_note(a)),
        ));
    }
    if let Some(err) = &a.error {
        n = n.child(NodeSpec::new(
            slot("error"),
            Role::Alert,
            TreeText::hexe(err.clone()),
        ));
    }
    let bar = id.child(&slot("buttons"));
    let mut buttons = NodeSpec::new(slot("buttons"), Role::Toolbar, TreeText::hexe("Buttons"));
    buttons.description = Some(TreeText::hexe("Nothing is sent."));
    let add = if a.moving > 0 { "Move and add" } else { "Add" };
    n.child(
        buttons
            .child(button(
                resolve,
                bar,
                "add",
                add,
                DialogButton::Add,
                ActionKind::Primary,
                a.focus == AddField::Add,
            ))
            .child(button(
                resolve,
                bar,
                "cancel",
                "Cancel",
                DialogButton::Cancel,
                ActionKind::Secondary,
                a.focus == AddField::Cancel,
            )),
    )
}

/// `It is in another group; it moves here.` and the like.
fn moving_note(a: &AddDialog) -> String {
    let n = a.tabs.len();
    if a.moving == 1 && n == 1 {
        "It is in another group; it moves here.".to_owned()
    } else {
        format!("{} of {n} are in other groups; they move here.", a.moving)
    }
}

fn status_text(s: RowStatus) -> (&'static str, Tone) {
    match s {
        RowStatus::InScope => ("in scope", Tone::Muted),
        RowStatus::OutOfScope => ("out of scope", Tone::Warn),
        RowStatus::NoTarget => ("no target", Tone::Warn),
    }
}

/// `at once` uses no jar at all (QA-1920); without shared cookies an
/// item's own switch has nothing to share.
fn jar_note(e: &EditDialog) -> Option<&'static str> {
    if e.mode == GroupMode::AtOnce {
        Some("no cookie jar at once")
    } else if e.cookies {
        None
    } else {
        Some("cookies not shared")
    }
}

fn capture_text(c: &CaptureDef) -> String {
    format!("{}  {} {}", c.name, c.from.label(), c.expr)
}

fn edit_tree(
    e: &EditDialog,
    problem: Option<&(TabId, String)>,
    mut n: NodeSpec,
    id: NodeId,
    resolve: &mut Resolve,
) -> NodeSpec {
    let fi = |f: EditField| EDIT_FIELDS.iter().position(|x| *x == f).unwrap_or(0);
    let cap_open = e.capture.is_some();
    let focus = |f: EditField| !cap_open && e.focus == f;
    n = n
        .child(
            text_field("name", "Name", &e.name, focus(EditField::Name)).action(act(
                resolve,
                id.child(&slot("name")),
                DialogPress::Field(fi(EditField::Name)),
                ActionKind::Primary,
            )),
        )
        .child(mode_field(e.mode, focus(EditField::Mode)).action(act(
            resolve,
            id.child(&slot("mode")),
            DialogPress::Button(DialogButton::CycleMode),
            ActionKind::Primary,
        )))
        .child({
            // Rule 12: the shared toggle name next to the tool's own id.
            let p = DialogPress::Button(DialogButton::ToggleCookies);
            let node_id = id.child(&slot("cookies"));
            let node = switch(
                "cookies",
                "Cookies shared",
                e.cookies,
                focus(EditField::Cookies),
            )
            .action(act(resolve, node_id, p, ActionKind::Primary));
            with_toggle(node, node_id, &press(p), resolve)
        });
    if let Some(note) = note(e.mode) {
        n = n.child(note);
    }
    n = n.child(NodeSpec::new(
        slot("header"),
        Role::Paragraph,
        TreeText::hexe("Items · Captures"),
    ));
    let items_id = id.child(&slot("items"));
    let total = u64::try_from(e.members.len()).unwrap_or(u64::MAX);
    let mut items =
        NodeSpec::new(slot("items"), Role::List, TreeText::hexe("Items")).count(Count {
            total,
            first_shown: 0,
        });
    for (i, (m, title, status)) in e.members.iter().enumerate() {
        let key = NodeKey::RecastTab(m.tab.0);
        let sel = i == e.selected;
        let mut state = NodeState::FOCUSABLE;
        if sel {
            state |= NodeState::SELECTED;
        }
        if sel && focus(EditField::Items) {
            state |= NodeState::FOCUSED;
        }
        // Its title is the target's; why it is `INVALID` is the
        // `problem` alert's.
        let mut item =
            NodeSpec::new(key.clone(), Role::ListItem, TreeText::hexe("Item")).value(target(title));
        item.description = Some(TreeText::hexe(status_text(*status).0));
        if problem.is_some_and(|(tab, _)| *tab == m.tab) {
            state |= NodeState::INVALID;
        }
        items = items.child(item.state(state).action(act(
            resolve,
            items_id.child(&key),
            DialogPress::Row(i),
            ActionKind::Primary,
        )));
    }
    n = n.child(items);
    if e.members.is_empty() {
        n = n.child(NodeSpec::new(
            slot("empty"),
            Role::Paragraph,
            TreeText::hexe("no items · Done deletes the group"),
        ));
    }
    let caps_id = id.child(&slot("captures"));
    let mut caps = NodeSpec::new(slot("captures"), Role::List, TreeText::hexe("Captures"));
    if let Some((m, _, _)) = e.members.get(e.selected) {
        for (i, c) in m.captures.iter().enumerate() {
            let key = NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX));
            caps = caps.child(
                NodeSpec::new(key.clone(), Role::ListItem, TreeText::hexe("Capture"))
                    .value(target(&capture_text(c)))
                    .action(act(
                        resolve,
                        caps_id.child(&key),
                        DialogPress::DropCapture(i),
                        ActionKind::Primary,
                    )),
            );
        }
    }
    n = n.child(caps);
    if let Some((m, _, _)) = e.members.get(e.selected) {
        // Rule 12: the shared toggle name next to the tool's own id.
        let p = DialogPress::Button(DialogButton::ToggleItemCookies);
        let node_id = id.child(&slot("item-cookies"));
        let mut f = switch(
            "item-cookies",
            "Cookies for this item",
            m.use_cookie_jar,
            focus(EditField::ItemCookies),
        )
        .action(act(resolve, node_id, p, ActionKind::Primary));
        f = with_toggle(f, node_id, &press(p), resolve);
        f.description = jar_note(e).map(TreeText::hexe);
        n = n.child(f);
    }
    if let Some(c) = &e.capture {
        let cid = id.child(&slot("capture"));
        let mut expr = text_field("expr", "Expr", &c.expr, c.focus == 2).action(act(
            resolve,
            cid.child(&slot("expr")),
            DialogPress::Field(2),
            ActionKind::Primary,
        ));
        if let Some(err) = &c.error {
            expr = expr.state(focused(c.focus == 2) | NodeState::INVALID);
            expr.description = Some(TreeText::hexe(err.clone()));
        }
        let bar = cid.child(&slot("buttons"));
        let form = NodeSpec::new(slot("capture"), Role::Group, TreeText::hexe("Capture"))
            .child(
                text_field("name", "Name", &c.name, c.focus == 0).action(act(
                    resolve,
                    cid.child(&slot("name")),
                    DialogPress::Field(0),
                    ActionKind::Primary,
                )),
            )
            .child(
                NodeSpec::new(
                    slot("where"),
                    Role::Field(choice(&CaptureWhere::ALL, CaptureWhere::label, c.from)),
                    TreeText::hexe("Where"),
                )
                .value(TreeText::hexe(c.from.label()))
                .state(focused(c.focus == 1))
                .action(act(
                    resolve,
                    cid.child(&slot("where")),
                    DialogPress::Button(DialogButton::CycleWhere),
                    ActionKind::Primary,
                )),
            )
            .child(expr)
            .child(
                NodeSpec::new(slot("buttons"), Role::Toolbar, TreeText::hexe("Buttons"))
                    .child(button(
                        resolve,
                        bar,
                        "add",
                        "Add capture",
                        DialogButton::SaveCapture,
                        ActionKind::Primary,
                        c.focus == 3,
                    ))
                    .child(button(
                        resolve,
                        bar,
                        "cancel",
                        "Cancel",
                        DialogButton::CancelCapture,
                        ActionKind::Secondary,
                        c.focus == 4,
                    )),
            );
        n = n.child(form);
    }
    let bar = id.child(&slot("capture-bar"));
    n = n.child(
        NodeSpec::new(
            slot("capture-bar"),
            Role::Toolbar,
            TreeText::hexe("Captures"),
        )
        .child(button(
            resolve,
            bar,
            "add-capture",
            "+ Capture",
            DialogButton::AddCapture,
            ActionKind::Secondary,
            focus(EditField::AddCapture),
        )),
    );
    // Why the mode cannot cast these items (QA-1920) wins over the
    // mixed-hosts note.
    match (problem, &e.note) {
        (Some((_, why)), _) => {
            n = n.child(NodeSpec::new(
                slot("problem"),
                Role::Alert,
                TreeText::hexe(why.clone()),
            ));
        }
        (None, Some(note)) => {
            n = n.child(NodeSpec::new(
                slot("hosts"),
                Role::Status,
                TreeText::hexe(note.clone()),
            ));
        }
        (None, None) => {}
    }
    let bar = id.child(&slot("buttons"));
    n = n.child(
        NodeSpec::new(slot("buttons"), Role::Toolbar, TreeText::hexe("Buttons"))
            .child(button(
                resolve,
                bar,
                "done",
                "Done",
                DialogButton::Done,
                ActionKind::Primary,
                focus(EditField::Done),
            ))
            .child(button(
                resolve,
                bar,
                "cancel",
                "Cancel",
                DialogButton::Cancel,
                ActionKind::Secondary,
                focus(EditField::Cancel),
            )),
    );
    let bar = id.child(&slot("remove"));
    n.child(
        NodeSpec::new(slot("remove"), Role::Toolbar, TreeText::hexe("Take out"))
            .child(button(
                resolve,
                bar,
                "remove-item",
                "Remove this item",
                DialogButton::RemoveItem,
                ActionKind::Destructive,
                focus(EditField::Remove),
            ))
            .child(button(
                resolve,
                bar,
                "delete-group",
                "Delete group",
                DialogButton::DeleteGroup,
                ActionKind::Destructive,
                focus(EditField::Delete),
            )),
    )
}

/// The text inputs the dialog's fields draw, keyed by their nodes.
pub(crate) fn paint<'a>(d: &'a GroupDialog, place: NodeId, paint: &mut Paint<'a>) {
    let id = place.child(&slot(KEY));
    match d {
        GroupDialog::Add(a) => paint.put(id.child(&slot("name")), PaintItem::Input(&a.name)),
        GroupDialog::Edit(e) => {
            paint.put(id.child(&slot("name")), PaintItem::Input(&e.name));
            if let Some(c) = &e.capture {
                let cid = id.child(&slot("capture"));
                paint.put(cid.child(&slot("name")), PaintItem::Input(&c.name));
                paint.put(cid.child(&slot("expr")), PaintItem::Input(&c.expr));
            }
        }
    }
}

// ---- layout -------------------------------------------------------------

/// Places rows of a dialog's inner area; a row past its bottom is not
/// placed.
struct Rows {
    inner: Rect,
    form: Form,
}

impl Rows {
    /// The whole of row `row`, if it is inside.
    fn at(&self, row: u16) -> Option<Rect> {
        (row < self.inner.height).then(|| {
            Rect::new(
                self.inner.x,
                self.inner.y.saturating_add(row),
                self.inner.width,
                1,
            )
        })
    }

    /// A row of `pieces` after the cue column.
    fn row(&mut self, id: NodeId, row: u16, cue: Cue, pieces: Vec<Piece>) {
        if let Some(r) = self.at(row) {
            self.form.put(
                id,
                r,
                Look::Row {
                    cue: Some(cue),
                    pieces,
                },
            );
        }
    }

    /// Field `id` on row `row`.
    fn field(&mut self, id: NodeId, row: u16, look: FieldLook) {
        if let Some(r) = self.at(row) {
            self.form.put(id, r, Look::Field(look));
        }
    }

    /// A button row on `row`, `indent` cells in, after `lead`.
    fn buttons(&mut self, id: NodeId, row: u16, indent: u16, lead: &str) {
        if let Some(r) = self.at(row) {
            let x = r.x.saturating_add(indent);
            let r = Rect::new(x, r.y, self.inner.right().saturating_sub(x), 1);
            self.form.put(
                id,
                r,
                Look::Buttons {
                    lead: lead.to_owned(),
                },
            );
        }
    }
}

/// Each note row with the key of its first part's `Paragraph`.
fn note_keys(rows: &[String]) -> Vec<(NodeKey, &String)> {
    let mut first = 0usize;
    rows.iter()
        .map(|r| {
            let key = NodeKey::Ordinal(u32::try_from(first).unwrap_or(u32::MAX));
            first += r.split(" · ").count();
            (key, r)
        })
        .collect()
}

/// A text field's look: cue column, label padded to `label_w` after
/// `indent`, value `cells` wide.
fn text_look(on: bool, indent: u16, label_w: u16, cells: u16) -> FieldLook {
    FieldLook {
        cue: Some(on),
        indent,
        label_w,
        cells,
        ..FieldLook::default()
    }
}

/// Where the open dialog `d` goes in `area` (the Recast area) and how
/// each of its nodes is drawn. `hint` is the items list's key hint.
pub(crate) fn layout(
    d: &GroupDialog,
    problem: Option<&(TabId, String)>,
    hint: &str,
    place: NodeId,
    area: Rect,
) -> Form {
    let id = place.child(&slot(KEY));
    let w = area.width.saturating_sub(4).min(DIALOG_MAX);
    match d {
        GroupDialog::Add(a) => add_layout(a, id, area, w),
        GroupDialog::Edit(e) => edit_layout(e, problem, hint, id, area, w),
    }
}

fn rows(area: Rect, w: u16, h: u16) -> Rows {
    let form = Form {
        rect: super::super::render::place(area, w, h),
        ..Form::default()
    };
    Rows {
        inner: form.inner(),
        form,
    }
}

fn add_layout(a: &AddDialog, id: NodeId, area: Rect, w: u16) -> Form {
    let new = a.choice >= a.groups.len();
    let list = a.groups.len() + 1;
    let note: Vec<String> = match a.mode.note() {
        Some(n) if new => note_rows(n, w.saturating_sub(2 + 14)),
        _ => Vec::new(),
    };
    let note_h = u16::try_from(note.len()).unwrap_or(0);
    let h = u16::try_from(list).unwrap_or(16).min(10) + 6 + if new { 2 } else { 0 } + note_h;
    let mut l = rows(area, w, h);
    if l.inner.height == 0 {
        return l.form;
    }
    let head = format!("Add {} to", a.what);
    let label_w = width(&head) + 3;
    let to = id.child(&slot("add-to"));
    let mut row = 1u16;
    let names: Vec<String> = a
        .groups
        .iter()
        .map(|(_, n)| display_text(n, 28))
        .chain(["New group…".to_owned()])
        .collect();
    for (i, name) in names.iter().enumerate() {
        let chosen = i == a.choice;
        let lead = if i == 0 {
            (format!("{head}   "), Tone::Text)
        } else {
            (" ".repeat(usize::from(label_w)), Tone::Plain)
        };
        let mark = if chosen { " ▾" } else { "" };
        let tone = if chosen { Tone::Strong } else { Tone::Muted };
        let key = if i < a.groups.len() {
            NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX))
        } else {
            slot("new")
        };
        l.row(
            to.child(&key),
            row,
            Cue::focus(i == 0 && a.focus == AddField::Choice),
            vec![lead, (format!("{name}{mark}"), tone)],
        );
        row += 1;
        if row >= l.inner.height.saturating_sub(3) {
            break;
        }
    }
    if new {
        let cells = l.inner.width.saturating_sub(16).min(40);
        l.field(
            id.child(&slot("name")),
            row,
            text_look(a.focus == AddField::Name, 0, 12, cells),
        );
        row += 1;
        l.field(
            id.child(&slot("mode")),
            row,
            text_look(a.focus == AddField::Mode, 0, 12, 0),
        );
        row += 1;
        // What `at once, single packet` really does, beside its name.
        let nid = id.child(&slot("note"));
        for (key, part) in note_keys(&note) {
            l.row(
                nid.child(&key),
                row,
                Cue::Blank,
                vec![(format!("            {part}"), Tone::Muted)],
            );
            row += 1;
        }
    }
    row += 1;
    if a.moving > 0 {
        l.row(
            id.child(&slot("moving")),
            row.saturating_sub(1),
            Cue::Blank,
            vec![(moving_note(a), Tone::Warn)],
        );
    }
    if let Some(err) = &a.error {
        l.row(
            id.child(&slot("error")),
            row.saturating_sub(1),
            Cue::Blank,
            vec![(err.clone(), Tone::Danger)],
        );
    }
    let at = row.min(l.inner.height.saturating_sub(1));
    l.buttons(id.child(&slot("buttons")), at, 2, "Nothing is sent.");
    l.form
}

#[allow(clippy::too_many_lines)] // one dialog's rows, top to bottom
fn edit_layout(
    e: &EditDialog,
    problem: Option<&(TabId, String)>,
    hint: &str,
    id: NodeId,
    area: Rect,
    w: u16,
) -> Form {
    let n = e.members.len();
    let list = u16::try_from(n.max(1)).unwrap_or(16);
    let capture_rows = if e.capture.is_some() { 5 } else { 0 };
    // The mode's note under it (row 2, blank otherwise); a second row when
    // it does not fit in one, everything below moving down.
    let note = e
        .mode
        .note()
        .map(|n| note_rows(n, w.saturating_sub(2 + 14)))
        .unwrap_or_default();
    let extra = u16::try_from(note.len().saturating_sub(1)).unwrap_or(0);
    let h = list + 11 + capture_rows + extra;
    let mut l = rows(area, w, h);
    let inner = l.inner;
    if inner.height == 0 {
        return l.form;
    }
    let cap_open = e.capture.is_some();
    let focus = |f: EditField| !cap_open && e.focus == f;
    l.field(
        id.child(&slot("name")),
        0,
        text_look(
            focus(EditField::Name),
            0,
            12,
            inner.width.saturating_sub(16).min(40),
        ),
    );
    // Mode, and Cookies shared beside it.
    l.field(
        id.child(&slot("mode")),
        1,
        FieldLook {
            underline: true,
            ..text_look(
                focus(EditField::Mode) || focus(EditField::Cookies),
                0,
                12,
                0,
            )
        },
    );
    let mode_w = width(&format!("{} ▾", e.mode.label()));
    let cx0 = inner.x + 14 + mode_w + 4;
    if cx0 + 20 <= inner.right() && inner.height > 1 {
        l.form.put(
            id.child(&slot("cookies")),
            Rect::new(cx0, inner.y + 1, inner.right().saturating_sub(cx0), 1),
            Look::Field(FieldLook {
                label_w: 16,
                underline: true,
                ..FieldLook::default()
            }),
        );
    }
    // What `at once, single packet` really does, beside its name (row 2,
    // otherwise blank; row 3 too when it takes two).
    let nid = id.child(&slot("note"));
    for (i, (key, part)) in note_keys(&note).into_iter().enumerate() {
        l.row(
            nid.child(&key),
            2 + u16::try_from(i).unwrap_or(0),
            Cue::Blank,
            vec![(format!("            {part}"), Tone::Muted)],
        );
    }
    // Items and the selected item's captures.
    let half = inner.width / 2;
    l.row(
        id.child(&slot("header")),
        3 + extra,
        Cue::Blank,
        vec![
            (
                format!("{:<w$}", "Items", w = usize::from(half.saturating_sub(2))),
                Tone::Muted,
            ),
            ("Captures".to_owned(), Tone::Muted),
        ],
    );
    let caps: Vec<&CaptureDef> = e
        .members
        .get(e.selected)
        .map(|(m, _, _)| m.captures.iter().collect())
        .unwrap_or_default();
    let items = id.child(&slot("items"));
    let cap_list = id.child(&slot("captures"));
    let shown = n.max(caps.len()).max(1);
    for i in 0..shown {
        let row = 4 + extra + u16::try_from(i).unwrap_or(0);
        if row >= inner.height.saturating_sub(4) {
            break;
        }
        let y = inner.y + row;
        if let Some((m, title, status)) = e.members.get(i) {
            // The member that cannot get a value it reads (QA-1920).
            let cross = problem.is_some_and(|(tab, _)| *tab == m.tab);
            let sel = i == e.selected;
            let num = format!("{} ", i + 1);
            let room = half.saturating_sub(4 + width(&num) + 14);
            let t = ellipsize(&display_text(title, room), room);
            let pad = usize::from(room.saturating_sub(width(&t)));
            let cue = if sel && focus(EditField::Items) {
                Cue::Focus
            } else if sel {
                Cue::Selected
            } else {
                Cue::Blank
            };
            let (status, tone) = status_text(*status);
            l.form.put(
                items.child(&NodeKey::RecastTab(m.tab.0)),
                Rect::new(inner.x, y, half, 1),
                Look::Row {
                    cue: Some(cue),
                    pieces: vec![
                        (num, Tone::Muted),
                        (t, if sel { Tone::Strong } else { Tone::Text }),
                        (" ".repeat(pad + 1), Tone::Plain),
                        ((if cross { "✗ " } else { "" }).to_owned(), Tone::Danger),
                        (status.to_owned(), tone),
                    ],
                },
            );
        } else if n == 0 && i == 0 {
            l.row(
                id.child(&slot("empty")),
                row,
                Cue::Blank,
                vec![("no items · Done deletes the group".to_owned(), Tone::Muted)],
            );
        }
        if let Some(c) = caps.get(i) {
            let x = inner.x + half;
            let room = inner.right().saturating_sub(x).saturating_sub(3);
            let key = NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX));
            l.form.put(
                cap_list.child(&key),
                Rect::new(x, y, room + 2, 1),
                Look::Row {
                    cue: None,
                    pieces: vec![
                        (
                            ellipsize(&display_text(&capture_text(c), room), room),
                            Tone::Text,
                        ),
                        (" ✕".to_owned(), Tone::Muted),
                    ],
                },
            );
        }
    }
    let after = 4 + extra + u16::try_from(shown).unwrap_or(1) + 1;
    // The selected item's own cookie switch (the engine's per-step
    // `use_cookie_jar`), under the list.
    if let Some((_, title, _)) = e.members.get(e.selected) {
        l.field(
            id.child(&slot("item-cookies")),
            after - 1,
            FieldLook {
                cue: Some(focus(EditField::ItemCookies)),
                label: Some(ellipsize(
                    &format!("Cookies for {}  ", display_text(title, 24)),
                    40,
                )),
                underline: true,
                ..FieldLook::default()
            },
        );
    }
    let mut row = after;
    if let Some(c) = &e.capture {
        let cid = id.child(&slot("capture"));
        l.field(
            cid.child(&slot("name")),
            row,
            text_look(c.focus == 0, 2, 10, 24),
        );
        l.field(
            cid.child(&slot("where")),
            row + 1,
            text_look(c.focus == 1, 2, 10, 0),
        );
        let mut expr = text_look(c.focus == 2, 2, 10, inner.width.saturating_sub(16));
        expr.problem = l.at(row + 3);
        l.field(cid.child(&slot("expr")), row + 2, expr);
        l.buttons(cid.child(&slot("buttons")), row + 4, 2, "");
        row += 5;
    }
    l.buttons(id.child(&slot("capture-bar")), row, 2, hint);
    let line = match (problem, &e.note) {
        (Some((_, why)), _) => Some((slot("problem"), why.clone(), Tone::Danger)),
        (None, Some(note)) => Some((slot("hosts"), note.clone(), Tone::Warn)),
        (None, None) => None,
    };
    if let Some((key, line, tone)) = line {
        let room = inner.width.saturating_sub(2);
        l.row(
            id.child(&key),
            row + 1,
            Cue::Blank,
            vec![(ellipsize(&line, room), tone)],
        );
    }
    // `[ Done ]` (the default) and `[ Cancel ]`; on the row under them, the
    // two that take items out, so Delete is never beside the default.
    let bottom = (row + 2).min(inner.height.saturating_sub(2));
    l.buttons(id.child(&slot("buttons")), bottom, 2, "");
    l.buttons(id.child(&slot("remove")), bottom + 1, 2, "");
    l.form
}
