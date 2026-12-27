//! The match-and-replace rule form as tree nodes and a form layout (MR,
//! `docs/ux/settings.md` §19 "Tree schema"): [`tree`] describes the open
//! form as a `MODAL` `Dialog` (a `Field` per shown field, the id line, the
//! inline error, the test's outcome, a button row); [`layout`] places it
//! over the Settings area as [`crate::ui::roles::form`] draws it.
//!
//! The rule's own text is the user's (HEXE text); the request lines the
//! test shows are the target's (`TreeText::target`, escaped). Nothing here
//! is agent-exposed (rule 10): a rule changes what the proxy sends.

use hexe_core::field::{FieldChoice, FieldKind};
use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, NodeAction, NodeId, NodeKey, NodeSpec,
    NodeState, Role, TreeText,
};
use ratatui::layout::Rect;

use super::rules::{Field, RuleForm, TestOutcome, TEST_LINES};
use super::rules_actions::RulesCmd;
use crate::action::Action;
use crate::keymap::Context;
use crate::line_input::MAX_INPUT_CHARS;
use crate::ui::ellipsize;
use crate::ui::roles::field::with_toggle;
use crate::ui::roles::field::Look as FieldLook;
use crate::ui::roles::form::{Form, Look, Piece, Tone};
use crate::ui::roles::{Paint, PaintItem};

/// The form's node key under the Settings place.
pub const KEY: &str = "rule-form";
/// Cells of a field's label column.
const LABEL_W: u16 = 15;
/// Widest the form gets.
const MAX_W: u16 = 78;

/// The resolve table as the builder grows it.
type Resolve = Vec<(NodeId, ActionName, Action)>;

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

/// `action` on node `id`, of `kind`; never an agent's (rule 10).
fn act(resolve: &mut Resolve, id: NodeId, action: Action, kind: ActionKind) -> NodeAction {
    let name = action.id();
    let a = NodeAction::new(name, action.title(), kind).agent(AgentExposure::Never);
    resolve.push((id, ActionName::new(name), action));
    a
}

/// The form's title.
pub fn title(f: &RuleForm) -> String {
    match &f.editing {
        Some((_, id)) => format!("Edit rule {id}"),
        None if !f.id.is_empty() => format!("Turn on rule {}", f.id),
        None => "Add rule".to_owned(),
    }
}

/// The field kind of `field` (choices listed).
fn kind(field: Field) -> FieldKind {
    let choices = |v: &[&str]| FieldKind::Choice {
        choices: v
            .iter()
            .map(|c| FieldChoice {
                value: (*c).to_owned(),
                label: (*c).to_owned(),
            })
            .collect(),
        default: v.first().map(|c| (*c).to_owned()).unwrap_or_default(),
    };
    match field {
        Field::Does => choices(&["replace", "set header", "remove header"]),
        Field::In => choices(&["request", "first-line", "headers", "body"]),
        Field::File => choices(&["project", "global"]),
        Field::Literal | Field::FixLength => FieldKind::Bool { default: true },
        Field::InScope => FieldKind::Bool { default: false },
        _ => FieldKind::Text {
            max: MAX_INPUT_CHARS,
            default: String::new(),
            hint: String::new(),
        },
    }
}

/// The muted line under the fields: the id and the file.
fn id_line(f: &RuleForm) -> String {
    let id = if f.id.is_empty() {
        "made from the name".to_owned()
    } else {
        f.id.clone()
    };
    format!("id {id} · {} hooks.toml", f.origin.label())
}

/// The test's outcome as rows of toned text (target text escaped).
pub fn test_rows(test: &(TestOutcome, String)) -> Vec<Vec<Piece>> {
    let (outcome, label) = test;
    let head = |text: String, tone: Tone| vec![vec![(text, tone)]];
    match outcome {
        TestOutcome::NoRequest => head(
            "Test · select a request in Traffic first".to_owned(),
            Tone::Warn,
        ),
        TestOutcome::TooLarge => head(
            format!("Test on {label} · too large to test here"),
            Tone::Warn,
        ),
        TestOutcome::Invalid(e) => head(format!("Test · {e}"), Tone::Danger),
        TestOutcome::Skipped(why) => head(format!("Test on {label} · skipped · {why}"), Tone::Warn),
        TestOutcome::NoChange => head(
            format!("Test on {label} · no change (pattern, host or scope)"),
            Tone::Muted,
        ),
        TestOutcome::Changed {
            before,
            after,
            more,
            sizes,
        } => {
            let mut rows = vec![vec![
                (format!("Test on {label} · "), Tone::Muted),
                (format!("{} B → {} B", sizes.0, sizes.1), Tone::Text),
                (
                    if *more { " · more lines changed" } else { "" }.to_owned(),
                    Tone::Muted,
                ),
            ]];
            rows.extend(
                before
                    .iter()
                    .map(|l| vec![("- ".to_owned(), Tone::Danger), (l.clone(), Tone::Text)]),
            );
            rows.extend(
                after
                    .iter()
                    .map(|l| vec![("+ ".to_owned(), Tone::Strong), (l.clone(), Tone::Text)]),
            );
            rows
        }
    }
}

/// `line` of a tested request for the tree: the value of a credential
/// header or a cookie is its length (`semantic-tree.md` §12).
fn tree_line(line: &str) -> String {
    match line.split_once(':') {
        Some((name, value)) if hexe_core::redact::secret_header_name(name) => format!(
            "{name}: {}",
            crate::apprentice::request_view::masked(value.trim().as_bytes())
        ),
        _ => line.to_owned(),
    }
}

/// The open form `f` as a `MODAL` `Dialog` node keyed [`KEY`] under
/// `place`, its actions pushed to `resolve`.
pub fn tree(f: &RuleForm, place: NodeId, resolve: &mut Resolve) -> NodeSpec {
    let id = place.child(&slot(KEY));
    let mut n = NodeSpec::new(slot(KEY), Role::Dialog, TreeText::hexe(title(f)))
        .state(NodeState::MODAL | NodeState::FOCUSED)
        .context(ContextName::new(Context::Settings.name()));
    for field in f.fields() {
        let key = slot(field.key());
        let mut state = NodeState::FOCUSABLE;
        if f.focus == field {
            state |= NodeState::FOCUSED;
        }
        let action = Action::Rules(RulesCmd::Field(field.index()));
        let node_id = id.child(&key);
        // On screen in full (the input paints it); a secret is its length.
        let secret =
            field == Field::Value && hexe_core::redact::secret_header_name(f.header.text());
        let value = if secret {
            crate::apprentice::request_view::masked(f.value.text().as_bytes())
        } else {
            f.shown(field)
        };
        let mut node = NodeSpec::new(
            key.clone(),
            Role::Field(kind(field)),
            TreeText::hexe(field.label()),
        )
        .value(TreeText::hexe(value))
        .state(state)
        .action(act(resolve, node_id, action.clone(), ActionKind::Primary));
        if field.typed() && f.focus == field {
            node = node.context(ContextName::new(Context::TextInput.name()));
        }
        // Rule 12: a bool field also answers the shared toggle name.
        if matches!(kind(field), FieldKind::Bool { .. }) {
            node = with_toggle(node, node_id, &action, resolve);
        }
        n = n.child(node);
    }
    n = n.child(NodeSpec::new(
        slot("id"),
        Role::Paragraph,
        TreeText::hexe(id_line(f)),
    ));
    if let Some(e) = &f.error {
        n = n.child(NodeSpec::new(
            slot("error"),
            Role::Alert,
            TreeText::hexe(e.clone()),
        ));
    }
    if let Some(t) = &f.test {
        let text: String = test_rows(t)
            .into_iter()
            .map(|r| {
                r.into_iter()
                    .map(|(s, _)| tree_line(&s))
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        n = n.child(
            NodeSpec::new(slot("test"), Role::Status, TreeText::hexe("Test"))
                .value(TreeText::target(text)),
        );
    }
    let bar = id.child(&slot("buttons"));
    let mut row = NodeSpec::new(slot("buttons"), Role::Toolbar, TreeText::hexe("Buttons"));
    let mut items: Vec<(&'static str, &'static str, Action, ActionKind)> = vec![
        (
            "save",
            "Save",
            Action::Rules(RulesCmd::Save),
            ActionKind::Primary,
        ),
        (
            "test",
            "Test",
            Action::Rules(RulesCmd::Test),
            ActionKind::Secondary,
        ),
    ];
    if f.editing.is_some() {
        items.push((
            "delete",
            "Delete",
            Action::Rules(RulesCmd::Delete),
            ActionKind::Secondary,
        ));
    }
    items.push(("cancel", "Cancel", Action::Cancel, ActionKind::Secondary));
    for (key, label, action, kind) in items {
        row = row.child(
            NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label))
                .state(NodeState::FOCUSABLE)
                .action(act(resolve, bar.child(&slot(key)), action, kind)),
        );
    }
    n.child(row).child(NodeSpec::new(
        slot("hint"),
        Role::Paragraph,
        TreeText::hexe(HINT),
    ))
}

/// The form's key line.
pub const HINT: &str = "Tab next field · Space or ←→ change · Enter saves · Esc cancels";

/// The typed fields' inputs, keyed by their nodes.
pub fn paint<'a>(f: &'a RuleForm, place: NodeId, paint: &mut Paint<'a>) {
    let id = place.child(&slot(KEY));
    for field in f.fields() {
        if let Some(input) = f.input(field) {
            paint.put(id.child(&slot(field.key())), PaintItem::Input(input));
        }
    }
}

/// Rows the form needs inside its border.
fn rows_needed(f: &RuleForm) -> u16 {
    let fields = u16::try_from(f.fields().len()).unwrap_or(12);
    let test = f
        .test
        .as_ref()
        .map_or(0, |t| u16::try_from(test_rows(t).len()).unwrap_or(1));
    // Blank, fields, blank, id, error, test, blank, buttons, hint.
    1 + fields + 1 + 1 + u16::from(f.error.is_some()) + test + 1 + 1 + 1
}

/// Where the open form goes in `area` (the Settings area) and how each of
/// its nodes is drawn.
pub fn layout(f: &RuleForm, place: NodeId, area: Rect) -> Form {
    let id = place.child(&slot(KEY));
    let w = area.width.saturating_sub(4).min(MAX_W);
    let h = (rows_needed(f) + 2).min(area.height);
    let mut form = Form {
        rect: crate::tools::recast::render::place(area, w, h),
        ..Form::default()
    };
    let inner = form.inner();
    if inner.height < 4 || inner.width < 24 {
        return form;
    }
    let line = |row: u16| {
        (row < inner.height)
            .then(|| Rect::new(inner.x + 1, inner.y + row, inner.width.saturating_sub(2), 1))
    };
    let mut row = 1;
    // The buttons and the hint keep the last two rows; fields fill down to
    // them (a short terminal drops the lines below the fields first).
    let last = inner.height.saturating_sub(2);
    for field in f.fields() {
        if row >= last {
            break;
        }
        if let Some(r) = line(row) {
            let cells = r.width.saturating_sub(2 + LABEL_W);
            form.put(
                id.child(&slot(field.key())),
                r,
                Look::Field(FieldLook {
                    cue: Some(f.focus == field),
                    label: None,
                    indent: 0,
                    label_w: LABEL_W,
                    cells,
                    underline: true,
                    problem: None,
                }),
            );
        }
        row += 1;
    }
    row += 1;
    let put = |form: &mut Form, key: &'static str, row: u16, pieces: Vec<Piece>| {
        if row < last {
            if let Some(r) = line(row) {
                let pieces = pieces
                    .into_iter()
                    .map(|(t, tone)| (ellipsize(&t, r.width), tone))
                    .collect();
                form.put(id.child(&slot(key)), r, Look::Row { cue: None, pieces });
            }
        }
    };
    put(&mut form, "id", row, vec![(id_line(f), Tone::Muted)]);
    row += 1;
    if let Some(e) = &f.error {
        put(&mut form, "error", row, vec![(e.clone(), Tone::Danger)]);
        row += 1;
    }
    if let Some(t) = &f.test {
        // One node, several rows: the first row carries the node; the
        // rest are drawn by the Settings render under it.
        let rows = test_rows(t);
        if let Some(first) = rows.first() {
            put(&mut form, "test", row, first.clone());
        }
    }
    if let Some(r) = line(last) {
        let x = r.x;
        form.put(
            id.child(&slot("buttons")),
            Rect::new(x, r.y, inner.right().saturating_sub(x), 1),
            Look::Buttons {
                lead: String::new(),
            },
        );
    }
    if let Some(r) = line(last + 1) {
        form.put(
            id.child(&slot("hint")),
            r,
            Look::Row {
                cue: None,
                pieces: vec![(ellipsize(HINT, r.width), Tone::Muted)],
            },
        );
    }
    form
}

/// The rows of the test's outcome after its first (drawn by the Settings
/// render under the `test` node's row): `(rect, pieces)` each, inside the
/// form, above the buttons.
pub fn test_tail(f: &RuleForm, form: &Form, place: NodeId) -> Vec<(Rect, Vec<Piece>)> {
    let Some(t) = &f.test else {
        return Vec::new();
    };
    let id = place.child(&slot(KEY)).child(&slot("test"));
    let Some(first) = form.slots.get(&id) else {
        return Vec::new();
    };
    let inner = form.inner();
    let last = inner.y + inner.height.saturating_sub(2);
    let max = 1 + 2 * TEST_LINES;
    test_rows(t)
        .into_iter()
        .take(max)
        .skip(1)
        .enumerate()
        .filter_map(|(k, pieces)| {
            let y = first.rect.y + 1 + u16::try_from(k).ok()?;
            (y < last).then(|| {
                let r = Rect { y, ..first.rect };
                let pieces = pieces
                    .into_iter()
                    .map(|(t, tone)| (ellipsize(&t, r.width), tone))
                    .collect();
                (r, pieces)
            })
        })
        .collect()
}

/// The open form as a tree of its own under `root/settings` (Settings
/// has no tree yet; the form is built the ported way so its nodes,
/// actions and snapshot are the ones the port keeps), with its resolve
/// table and the place's id.
pub fn built(f: &RuleForm) -> (crate::tree::Tree, Resolve, NodeId) {
    let root_key = crate::dispatch::root_key();
    let place = NodeId::root(&root_key).child(&slot("settings"));
    let mut resolve = Vec::new();
    let dialog = tree(f, place, &mut resolve);
    let spec = NodeSpec::new(root_key, Role::Window, TreeText::hexe("HEXE")).child(
        NodeSpec::new(
            slot("settings"),
            Role::Place("settings".into()),
            TreeText::hexe("Settings"),
        )
        .child(dialog),
    );
    let tree = crate::tree::TreeBuilder::new().build(spec);
    (tree, resolve, place)
}

/// Draws the open form over `area` (the Settings area): the tree's
/// dialog through the form role renderer, then the test's further rows.
pub fn draw(
    f: &RuleForm,
    area: Rect,
    frame: &mut ratatui::Frame,
    hits: &mut crate::hit::HitMap,
    theme: &crate::theme::Theme,
) {
    let (tree, resolve, place) = built(f);
    let Some(node) = tree.get(place.child(&slot(KEY))) else {
        return;
    };
    let form = layout(f, place, area);
    let mut p = Paint::new();
    paint(f, place, &mut p);
    let actions = crate::ui::roles::Actions(&resolve);
    crate::ui::roles::form::draw(&tree, node, &form, &actions, &p, area, frame, hits, theme);
    for (r, pieces) in test_tail(f, &form, place) {
        let spans: Vec<ratatui::text::Span> = pieces
            .into_iter()
            .map(|(t, tone)| ratatui::text::Span::styled(t, tone.style(theme)))
            .collect();
        frame.render_widget(
            ratatui::widgets::Paragraph::new(ratatui::text::Line::from(spans)),
            r,
        );
    }
}
