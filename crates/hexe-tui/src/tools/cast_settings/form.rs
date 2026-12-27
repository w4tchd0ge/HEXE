//! Cast Settings' dialogs as tree nodes and a form layout (QA-2777,
//! `docs/ux/recast.md` "Tree schema", §C.4): [`tree`] describes Edit
//! decoded and Transmute… as a `Dialog` (a text `Field`, the rows it
//! shows, a button row; Transmute… also its chain strip and the
//! operations); [`layout`] places them in the Recast area as
//! [`crate::ui::roles::form`] draws them.
//!
//! Nothing here is agent-exposed (§12): applying changes the request a
//! cast sends.

use hexe_core::field::FieldKind;
use hexe_core::transmuter::selection::escape_display;
use hexe_core::transmuter::Transform;
use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, Count, NodeAction, NodeId, NodeKey,
    NodeSpec, NodeState, Role, TreeText,
};
use ratatui::layout::Rect;

use super::actions::CastSettingsCmd;
use super::{Dialog, EditDialog, Picker, Preview};
use crate::action::Action;
use crate::keymap::Context;
use crate::line_input::{LineInput, MAX_INPUT_CHARS};
use crate::ui::ellipsize;
use crate::ui::roles::field::Look as FieldLook;
use crate::ui::roles::form::{Form, Look, Piece, Tone};
use crate::ui::roles::{Paint, PaintItem};

/// The dialog's node key under `Place(recast)`.
pub const KEY: &str = "settings-dialog";

/// Longest text kept as a node value (bytes shown escaped).
const VALUE_CELLS: usize = 120;

/// The resolve table as the builder grows it.
type Resolve = Vec<(NodeId, ActionName, Action)>;

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

/// `action` on node `id`, of `kind`; never an agent's (§12).
fn act(resolve: &mut Resolve, id: NodeId, action: Action, kind: ActionKind) -> NodeAction {
    let name = action.id();
    let a = NodeAction::new(name, action.title(), kind).agent(AgentExposure::Never);
    resolve.push((id, ActionName::new(name), action));
    a
}

/// `bytes` for the tree: escaped, or their length alone for a secret.
fn shown(bytes: &[u8], secret: bool) -> String {
    if secret {
        crate::apprentice::request_view::masked(bytes)
    } else {
        escape_display(bytes, VALUE_CELLS)
    }
}

/// The dialog's text field: focused, holding the text input's keys. The
/// text of a `secret` stays on screen; the node holds its length.
pub fn text_field(
    key: &'static str,
    label: &'static str,
    input: &LineInput,
    secret: bool,
) -> NodeSpec {
    NodeSpec::new(
        slot(key),
        Role::Field(FieldKind::Text {
            max: MAX_INPUT_CHARS,
            default: String::new(),
            hint: String::new(),
        }),
        TreeText::hexe(label),
    )
    .value(TreeText::target(ellipsize(
        &shown(input.text().as_bytes(), secret),
        u16::try_from(VALUE_CELLS).unwrap_or(u16::MAX),
    )))
    .state(NodeState::FOCUSABLE | NodeState::FOCUSED)
    .context(ContextName::new(Context::TextInput.name()))
}

/// What the dialog's title says.
fn title(d: &Dialog) -> &'static str {
    match d {
        Dialog::Edit(_) => "Edit decoded",
        Dialog::Transmute(_) => "Transmute selection",
        Dialog::Value(_) => "Edit value",
    }
}

/// The open dialog `d` as a `MODAL` `Dialog` node keyed [`KEY`] under
/// `place`, its buttons' actions pushed to `resolve`. `secret`: the
/// selection it works on touches a secret value.
pub fn tree(d: &Dialog, place: NodeId, secret: bool, resolve: &mut Resolve) -> NodeSpec {
    let id = place.child(&slot(KEY));
    let n = NodeSpec::new(slot(KEY), Role::Dialog, TreeText::hexe(title(d)))
        .state(NodeState::MODAL | NodeState::FOCUSED)
        .context(ContextName::new(Context::CastSettings.name()));
    match d {
        Dialog::Edit(e) => edit_tree(e, n, id, secret, resolve),
        Dialog::Transmute(t) => picker_tree(t, n, id, secret, resolve),
        // Edited in its row, not in a box ([`super::Pane::boxed_dialog`]).
        Dialog::Value(_) => n,
    }
}

/// `base64 ↔ base64 › url ↔ url`: the layers Edit decoded encodes back
/// through.
fn through(e: &EditDialog) -> String {
    let layers: Vec<String> = e
        .layers
        .layers
        .iter()
        .take(e.depth + 1)
        .map(|l| match l.encode {
            Some(enc) => format!("{} ↔ {}", l.decode.id(), enc.id()),
            None => format!("{} (one-way)", l.decode.id()),
        })
        .collect();
    format!("encodes back through {}", layers.join(" › "))
}

/// A button row: `(key, label, action, primary, enabled)`.
fn buttons(
    resolve: &mut Resolve,
    id: NodeId,
    items: &[(&'static str, &'static str, Action, bool, bool)],
) -> NodeSpec {
    let bar = id.child(&slot("buttons"));
    let mut row = NodeSpec::new(slot("buttons"), Role::Toolbar, TreeText::hexe("Buttons"));
    for (key, label, action, primary, enabled) in items {
        let kind = if *primary {
            ActionKind::Primary
        } else {
            ActionKind::Secondary
        };
        let mut state = NodeState::FOCUSABLE;
        if !enabled {
            state |= NodeState::DISABLED;
        }
        row = row.child(
            NodeSpec::new(slot(key), Role::Button, TreeText::hexe(*label))
                .state(state)
                .action(act(resolve, bar.child(&slot(key)), action.clone(), kind)),
        );
    }
    row
}

fn apply() -> Action {
    Action::CastSettings(CastSettingsCmd::Apply)
}

fn edit_tree(
    e: &EditDialog,
    n: NodeSpec,
    id: NodeId,
    secret: bool,
    resolve: &mut Resolve,
) -> NodeSpec {
    let preview = match e.preview() {
        Ok(b) => NodeSpec::new(
            slot("preview"),
            Role::Paragraph,
            TreeText::hexe("Replaces with"),
        )
        .value(TreeText::target(shown(&b, secret))),
        Err(msg) => NodeSpec::new(slot("preview"), Role::Status, TreeText::hexe(msg)),
    };
    let mut n = n
        .child(text_field("value", "Decoded value", &e.input, secret))
        .child(NodeSpec::new(
            slot("through"),
            Role::Paragraph,
            TreeText::hexe(through(e)),
        ))
        .child(preview);
    if let Some(err) = &e.error {
        n = n.child(NodeSpec::new(
            slot("error"),
            Role::Alert,
            TreeText::hexe(err.clone()),
        ));
    }
    let ok = e.preview().is_ok();
    n.child(buttons(
        resolve,
        id,
        &[
            ("apply", "Apply", apply(), true, ok),
            ("cancel", "Cancel", Action::Cancel, false, true),
        ],
    ))
    .child(NodeSpec::new(
        slot("hint"),
        Role::Paragraph,
        TreeText::hexe("Enter applies · Esc cancels"),
    ))
}

/// Where operation `op` is in the catalog (what a pick names).
fn catalog_index(op: &Transform) -> usize {
    Transform::CATALOG.iter().position(|c| c == op).unwrap_or(0)
}

/// The picker's preview: `before → after`, the sizes when it is ready.
fn preview_pieces(t: &Picker, room: usize) -> Vec<Piece> {
    let before = escape_display(&t.input, room);
    let after = match &t.preview {
        Preview::Empty => (String::new(), Tone::Muted),
        Preview::Pending(_) => ("previewing…".to_owned(), Tone::Muted),
        Preview::Ready(Ok(b)) => (
            format!(
                "{}   {} B → {} B",
                escape_display(b, room),
                t.input.len(),
                b.len()
            ),
            Tone::Text,
        ),
        Preview::Ready(Err(e)) => (e.clone(), Tone::Warn),
    };
    vec![(before, Tone::Text), (" → ".to_owned(), Tone::Muted), after]
}

fn picker_tree(
    t: &Picker,
    n: NodeSpec,
    id: NodeId,
    secret: bool,
    resolve: &mut Resolve,
) -> NodeSpec {
    let chain_id = id.child(&slot("chain"));
    let mut chain = NodeSpec::new(slot("chain"), Role::List, TreeText::hexe("Chain"));
    for (i, step) in t.chain.iter().enumerate() {
        let key = NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX));
        chain = chain.child(
            NodeSpec::new(key.clone(), Role::ListItem, TreeText::hexe(step.id())).action(act(
                resolve,
                chain_id.child(&key),
                Action::CastSettings(CastSettingsCmd::DropStep(i)),
                ActionKind::Primary,
            )),
        );
    }
    let ops_id = id.child(&slot("operations"));
    let matches = t.matches();
    let pick = t.pick.min(matches.len().saturating_sub(1));
    let mut ops = NodeSpec::new(
        slot("operations"),
        Role::ListBox,
        TreeText::hexe("Operations"),
    )
    .count(Count {
        total: u64::try_from(matches.len()).unwrap_or(u64::MAX),
        first_shown: 0,
    });
    for (k, op) in matches.iter().enumerate() {
        let key = slot(op.id());
        let state = if k == pick {
            NodeState::SELECTED
        } else {
            NodeState::EMPTY
        };
        ops = ops.child(
            NodeSpec::new(key.clone(), Role::ListBoxOption, TreeText::hexe(op.id()))
                .value(TreeText::hexe(op.title()))
                .state(state)
                .action(act(
                    resolve,
                    ops_id.child(&key),
                    Action::CastSettings(CastSettingsCmd::PickOp(catalog_index(op))),
                    ActionKind::Primary,
                )),
        );
    }
    let mut n = n
        .child(chain)
        .child(text_field("filter", "Filter", &t.filter, false))
        .child(ops);
    if matches.is_empty() {
        n = n.child(NodeSpec::new(
            slot("no-match"),
            Role::Paragraph,
            TreeText::hexe("no operation matches"),
        ));
    }
    let preview: String = match &t.preview {
        Preview::Ready(Ok(b)) if secret => {
            format!("{} → {}", shown(&t.input, true), shown(b, true))
        }
        _ if secret => shown(&t.input, true),
        _ => preview_pieces(t, VALUE_CELLS)
            .into_iter()
            .map(|(s, _)| s)
            .collect(),
    };
    n = n.child(
        NodeSpec::new(slot("preview"), Role::Status, TreeText::hexe("Preview"))
            .value(TreeText::target(preview)),
    );
    let ok = t.result().is_some();
    let items: Vec<(&'static str, &'static str, Action, bool, bool)> = if t.read_only {
        vec![
            ("copy", "Copy result", apply(), true, ok),
            (
                "transmuter",
                "Open in Transmuter",
                Action::SendToTransmuter,
                false,
                true,
            ),
            ("cancel", "Cancel", Action::Cancel, false, true),
        ]
    } else {
        vec![
            ("apply", "Apply", apply(), true, ok),
            ("cancel", "Cancel", Action::Cancel, false, true),
        ]
    };
    n.child(buttons(resolve, id, &items)).child(NodeSpec::new(
        slot("hint"),
        Role::Paragraph,
        TreeText::hexe("type to filter · ↑↓ pick · Enter adds · Backspace removes last"),
    ))
}

/// The dialog's text input, keyed by its field.
pub fn paint<'a>(d: &'a Dialog, place: NodeId, paint: &mut Paint<'a>) {
    let id = place.child(&slot(KEY));
    match d {
        Dialog::Edit(e) => paint.put(id.child(&slot("value")), PaintItem::Input(&e.input)),
        Dialog::Transmute(t) => {
            paint.put(id.child(&slot("filter")), PaintItem::Input(&t.filter));
        }
        Dialog::Value(_) => {}
    }
}

// ---- layout -------------------------------------------------------------

/// Row `row` of `inner` one cell in from each side, if it is inside.
fn line(inner: Rect, row: u16) -> Option<Rect> {
    (row < inner.height)
        .then(|| Rect::new(inner.x + 1, inner.y + row, inner.width.saturating_sub(2), 1))
}

/// Puts `id` on row `row` as `pieces`, if the row is inside.
fn put_line(form: &mut Form, inner: Rect, id: NodeId, row: u16, pieces: Vec<Piece>) {
    if let Some(r) = line(inner, row) {
        form.put(id, r, Look::Row { cue: None, pieces });
    }
}

/// The text field on row `row`, the inner width less a cell each side.
fn put_field(form: &mut Form, inner: Rect, id: NodeId, row: u16) {
    if let Some(r) = line(inner, row) {
        form.put(
            id,
            r,
            Look::Field(FieldLook {
                label: Some(String::new()),
                cells: r.width,
                ..FieldLook::default()
            }),
        );
    }
}

/// The button row on `row`, from one cell in to the right edge.
fn put_buttons(form: &mut Form, inner: Rect, id: NodeId, row: u16) {
    if row < inner.height {
        let x = inner.x + 1;
        form.put(
            id,
            Rect::new(x, inner.y + row, inner.right().saturating_sub(x), 1),
            Look::Buttons {
                lead: String::new(),
            },
        );
    }
}

/// Where the open dialog `d` goes in `area` (the Recast area) and how each
/// of its nodes is drawn. `enter` is the live label of the key that adds
/// the picked operation in Transmute… (`Enter`).
pub fn layout(d: &Dialog, place: NodeId, area: Rect, enter: &str) -> Form {
    let id = place.child(&slot(KEY));
    match d {
        Dialog::Edit(e) => edit_layout(e, id, area),
        Dialog::Transmute(t) => picker_layout(t, id, area, enter),
        Dialog::Value(_) => Form::default(),
    }
}

fn boxed(area: Rect, w: u16, h: u16) -> Form {
    Form {
        rect: crate::tools::recast::render::place(area, w, h),
        ..Form::default()
    }
}

fn edit_layout(e: &EditDialog, id: NodeId, area: Rect) -> Form {
    let w = area.width.saturating_sub(4).min(72);
    let mut f = boxed(area, w, 10);
    let inner = f.inner();
    if inner.height == 0 {
        return f;
    }
    put_field(&mut f, inner, id.child(&slot("value")), 0);
    put_line(
        &mut f,
        inner,
        id.child(&slot("through")),
        2,
        vec![(through(e), Tone::Muted)],
    );
    let room = usize::from(inner.width.saturating_sub(16));
    let preview = match e.preview() {
        Ok(b) => vec![
            ("replaces with  ".to_owned(), Tone::Muted),
            (escape_display(&b, room), Tone::Text),
        ],
        Err(msg) => vec![(msg, Tone::Warn)],
    };
    put_line(&mut f, inner, id.child(&slot("preview")), 3, preview);
    if let Some(err) = &e.error {
        put_line(
            &mut f,
            inner,
            id.child(&slot("error")),
            4,
            vec![(err.clone(), Tone::Danger)],
        );
    }
    put_buttons(
        &mut f,
        inner,
        id.child(&slot("buttons")),
        inner.height.saturating_sub(2),
    );
    put_line(
        &mut f,
        inner,
        id.child(&slot("hint")),
        inner.height.saturating_sub(1),
        vec![("Enter applies · Esc cancels".to_owned(), Tone::Muted)],
    );
    f
}

fn picker_layout(t: &Picker, id: NodeId, area: Rect, enter: &str) -> Form {
    let w = area.width.saturating_sub(4).min(76);
    let h = area.height.saturating_sub(2).clamp(8, 20);
    let mut f = boxed(area, w, h);
    let inner = f.inner();
    if inner.height < 4 {
        return f;
    }
    // The chain strip: each step a click target that removes it.
    let x = inner.x + 1;
    f.put(
        id.child(&slot("chain")),
        Rect::new(x, inner.y, inner.right().saturating_sub(x), 1),
        Look::Strip {
            placeholder: "pick an operation".to_owned(),
        },
    );
    put_field(&mut f, inner, id.child(&slot("filter")), 1);
    // The list, scrolled to keep the pick in view.
    let list_rows = inner.height.saturating_sub(7);
    let matches = t.matches();
    let pick = t.pick.min(matches.len().saturating_sub(1));
    let top = pick.saturating_sub(usize::from(list_rows).saturating_sub(1));
    let ops = id.child(&slot("operations"));
    for (k, op) in matches
        .iter()
        .enumerate()
        .skip(top)
        .take(usize::from(list_rows))
    {
        let row = 2 + u16::try_from(k - top).unwrap_or(0);
        let r = Rect::new(inner.x + 1, inner.y + row, inner.width.saturating_sub(2), 1);
        let text = format!("{:<24} {}", op.id(), op.title());
        let tone = if k == pick {
            Tone::Selected
        } else {
            Tone::Text
        };
        f.put(
            ops.child(&slot(op.id())),
            r,
            Look::Row {
                cue: None,
                pieces: vec![(ellipsize(&text, r.width), tone)],
            },
        );
    }
    if matches.is_empty() {
        put_line(
            &mut f,
            inner,
            id.child(&slot("no-match")),
            2,
            vec![("no operation matches".to_owned(), Tone::Muted)],
        );
    }
    let room = usize::from(inner.width.saturating_sub(4)) / 2;
    put_line(
        &mut f,
        inner,
        id.child(&slot("preview")),
        inner.height.saturating_sub(4),
        preview_pieces(t, room),
    );
    put_buttons(
        &mut f,
        inner,
        id.child(&slot("buttons")),
        inner.height.saturating_sub(2),
    );
    // Applying is `[ Apply ]` only (QA review): Enter adds the picked
    // operation, never applies.
    put_line(
        &mut f,
        inner,
        id.child(&slot("hint")),
        inner.height.saturating_sub(1),
        vec![(
            format!("type to filter · ↑↓ pick · {enter} adds · Backspace removes last"),
            Tone::Muted,
        )],
    );
    f
}
