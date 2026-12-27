//! The recipe workbench's semantic tree (ST5, schema in
//! `docs/ux/transmuter-recipe.md` "Tree schema"): the `Place(transmuter)`
//! node of the recipe view. Under it: Operations as the picker (a `MODAL`
//! dialog; while the left bar shows Operations its nodes are under the
//! bar's entry instead, [`super::shelf`]), Recipe (the description, the steps as a
//! `List` of `ListItem`s with their grip, switch, title, problem and
//! delete controls, the expanded step's arguments as `Field`s), Input,
//! Output (its rule buttons as a `Toolbar`), and an open dialog or the
//! Suggest recipe overlay (`MODAL`).
//!
//! Every control resolves to the `Action` its click region carried before
//! the port (`RecipeCmd::Click(…)` or the rule button's command), so the
//! mouse, keys and the palette behave as they did. [`Ids`] names the
//! nodes the renderer places, from the same keys.
//!
//! **Chain.** The focus path's contexts are the view's pane chain exactly
//! (pinned in the tests): an open dialog adds `text_input`, the picker and
//! the catalog `transmuter_catalog`, the steps `list` then
//! `transmuter_steps`, the expanded step's arguments `transmuter_args`,
//! Input and Output `editor`, the place `transmuter_recipe`.
//!
//! **Origins (§12).** Operation titles are HEXE's (a plugin's are the
//! plugin's); a comment, a step's summary, a library file's name and a
//! candidate's text are the user's or a file's (`Origin::Target`). A
//! secret argument's value is never in the tree (`set` / `unset` only).
//! Nothing here is offered to agents.

use std::borrow::Cow;

use hexe_core::tree::{ActionKind, Count, NodeId, NodeKey, NodeSpec, NodeState, Role, TreeText};
use serde_json::Value;

use super::cmd::{Click, DialogPart, FieldPart, RecipeCmd, StepPart};
use super::dialog::{Dialog, DialogKind};
use super::model;
use super::suggest::Suggest;
use super::{CatLine, Form, RecipeView, CATALOG, INPUT, OUTPUT, RECIPE};
use crate::action::Action;
use crate::keymap::Context;
use crate::tools::transmuter::actions::TransmuterCmd;
use crate::tools::transmuter::tree::{act, ctx, owned, slot, Resolve};
use crate::ui::roles::reorder::ItemMove;

/// Longest text kept as a node value.
const VALUE_CHARS: usize = 120;

fn rc(c: RecipeCmd) -> Action {
    Action::Transmuter(TransmuterCmd::Recipe(c))
}

fn click(c: Click) -> Action {
    rc(RecipeCmd::Click(c))
}

fn ordinal(i: usize) -> NodeKey {
    NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX))
}

/// `text` on one line and cut, as a file's or the user's text.
fn untrusted(text: &str) -> TreeText {
    let one: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(VALUE_CHARS)
        .collect();
    TreeText::target(one)
}

/// Operation `id`'s row in the catalog at `base`. A favourite is listed
/// twice, in Favourites and in its group, so the first has a key of its
/// own.
pub(super) fn row_id(base: NodeId, id: &str, in_favourites: bool) -> NodeId {
    base.child(&slot("operations"))
        .child(&row_key(id, in_favourites))
}

fn row_key(id: &str, in_favourites: bool) -> NodeKey {
    if in_favourites {
        owned(format!("favourite:{id}"))
    } else {
        owned(id.to_owned())
    }
}

/// The key of a catalog row's star.
pub(super) fn star_key() -> NodeKey {
    slot("favourite")
}

/// The ids the renderer places nodes by.
pub(crate) struct Ids;

impl Ids {
    fn place() -> NodeId {
        crate::tools::transmuter::tree::Ids::place()
    }

    /// Pane `pane`'s node.
    pub fn pane(pane: usize) -> NodeId {
        match pane {
            CATALOG => Self::catalog(),
            INPUT => Self::input(),
            OUTPUT => Self::output(),
            _ => Self::recipe(),
        }
    }

    /// Operations as the picker.
    pub fn catalog() -> NodeId {
        Self::place().child(&slot("catalog"))
    }

    /// `+ add step…` under the last step.
    pub fn add_step() -> NodeId {
        Self::recipe().child(&slot("add"))
    }

    /// The Recipe pane.
    pub fn recipe() -> NodeId {
        Self::place().child(&slot("recipe"))
    }

    /// Step `i`'s row.
    pub fn step(i: usize) -> NodeId {
        Self::recipe()
            .child(&slot("steps"))
            .child(&slot("list"))
            .child(&ordinal(i))
    }

    /// Input.
    pub fn input() -> NodeId {
        Self::place().child(&slot("input"))
    }

    /// Output.
    pub fn output() -> NodeId {
        Self::place().child(&slot("output"))
    }

    /// Output's rule button `key`.
    pub fn output_button(key: &'static str) -> NodeId {
        Self::output().child(&slot("bar")).child(&slot(key))
    }

    /// The node a click lands on, by the click.
    pub fn click(c: Click) -> Option<NodeId> {
        Some(match c {
            Click::Step { step, part } => {
                Self::step(usize::from(step)).child(&slot(step_part(part)))
            }
            Click::Field { field, part, .. } => {
                let f = Self::recipe()
                    .child(&slot("args"))
                    .child(&owned(format!("field-{field}")));
                match field_part(part) {
                    None => f,
                    Some(k) => f.child(&slot(k)),
                }
            }
            Click::Description => Self::recipe().child(&slot("description")),
            Click::Show(p) if usize::from(p) == INPUT => Self::recipe().child(&slot("show-input")),
            Click::Show(p) if usize::from(p) == RECIPE => Self::input().child(&slot("show-recipe")),
            Click::Final => Self::output_button("final"),
            Click::OutputHex(false) => Self::output_button("text"),
            Click::OutputHex(true) => Self::output_button("hex"),
            Click::Dialog(DialogPart::Row(n)) => Self::dialog()
                .child(&slot("rows"))
                .child(&ordinal(usize::from(n))),
            Click::Dialog(part) => Self::dialog().child(&dialog_part(part)),
            Click::Suggest(DialogPart::Row(n)) => Self::suggest()
                .child(&slot("candidates"))
                .child(&ordinal(usize::from(n))),
            Click::Suggest(part) => Self::suggest().child(&suggest_part(part)),
            _ => return None,
        })
    }

    /// An open dialog.
    pub fn dialog() -> NodeId {
        Self::place().child(&slot("dialog"))
    }

    /// The Suggest recipe overlay.
    pub fn suggest() -> NodeId {
        Self::place().child(&slot("suggest"))
    }
}

fn step_part(p: StepPart) -> &'static str {
    match p {
        StepPart::Grip => "move",
        StepPart::Switch => "switch",
        StepPart::Title => "edit",
        StepPart::Delete => "delete",
        StepPart::Problem => "problem",
        StepPart::Value => "value",
    }
}

/// A field part's child key (`None`: the field node itself).
fn field_part(p: FieldPart) -> Option<&'static str> {
    match p {
        FieldPart::Value => None,
        FieldPart::Prev => Some("prev"),
        FieldPart::Next => Some("next"),
        FieldPart::Format => Some("format"),
        FieldPart::Reveal => Some("reveal"),
        FieldPart::Random => Some("random"),
    }
}

/// A dialog control's key (`Row(n)` sits in the dialog's list: see
/// [`Ids::click`]).
fn dialog_part(p: DialogPart) -> NodeKey {
    match p {
        DialogPart::Confirm => slot("confirm"),
        DialogPart::Cancel => slot("cancel"),
        DialogPart::Check => slot("check"),
        DialogPart::Field(n) => owned(format!("field-{n}")),
        DialogPart::Row(_) => slot("rows"),
    }
}

/// A Suggest recipe control's key (`Row(n)` sits in the candidates).
fn suggest_part(p: DialogPart) -> NodeKey {
    match p {
        DialogPart::Confirm => slot("insert"),
        DialogPart::Cancel => slot("close"),
        DialogPart::Check => slot("intensive"),
        DialogPart::Field(_) => slot("crib"),
        DialogPart::Row(_) => slot("candidates"),
    }
}

pub(crate) use crate::tools::lens_tree::Nodes;

/// The recipe view's tree under the window root, as a frame's [`Nodes`].
pub(crate) fn nodes(v: &RecipeView, show_focus: bool, shown: Option<[bool; 4]>) -> Nodes {
    let mut resolve = Vec::new();
    let place = place(v, show_focus, shown, &mut resolve);
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(place);
    Nodes::new(root, resolve)
}

/// Who holds the keys: a dialog, the picker, or a pane.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holder {
    Dialog,
    Picker,
    Pane(usize),
    Nobody,
}

/// The recipe view's place node. `shown`: which panes the frame draws
/// (`None`: no layout, nothing hidden).
pub(crate) fn place(
    v: &RecipeView,
    show_focus: bool,
    shown: Option<[bool; 4]>,
    resolve: &mut Resolve,
) -> NodeSpec {
    let holder = if !show_focus {
        Holder::Nobody
    } else if v.dialog.is_some() || v.suggest.is_some() {
        Holder::Dialog
    } else if v.picker {
        Holder::Picker
    } else {
        Holder::Pane(v.panes().focus())
    };
    let hidden = |pane: usize| shown.is_some_and(|s| !s.get(pane).copied().unwrap_or(true));
    let form = v.shape();
    let mut place = NodeSpec::new(
        slot("transmuter"),
        Role::Place(Cow::Borrowed("transmuter")),
        TreeText::hexe("Transmuter"),
    )
    .value(TreeText::hexe("recipe"))
    .context(ctx(Context::TransmuterRecipe));

    place = place.child(recipe(v, holder, form, hidden(RECIPE), resolve));
    place = place.child(input(v, holder, form, hidden(INPUT), resolve));
    place = place.child(output(v, holder, hidden(OUTPUT), resolve));
    // The picker is drawn over the panes, so it comes last. The page's
    // nodes are the left bar's.
    if v.picker && !v.page_on() {
        let focused = holder == Holder::Picker;
        place = place.child(catalog(v, true, focused, Ids::catalog(), resolve));
    }
    overlays(v, place, holder, resolve)
}

fn overlays(
    v: &RecipeView,
    mut place: NodeSpec,
    holder: Holder,
    resolve: &mut Resolve,
) -> NodeSpec {
    if let Some(d) = &v.dialog {
        place = place.child(dialog(d, holder == Holder::Dialog, resolve));
    } else if let Some(sg) = &v.suggest {
        place = place.child(suggest(sg, holder == Holder::Dialog, resolve));
    }
    place
}

/// The catalog at `base`: the search field and the operations shown, as
/// the picker (a dialog) or the left bar's page.
pub(super) fn catalog(
    v: &RecipeView,
    picker: bool,
    focused: bool,
    base: NodeId,
    resolve: &mut Resolve,
) -> NodeSpec {
    let favourites = v.favourite_rows();
    let lines = v.catalog_lines();
    let total_ops = lines
        .iter()
        .filter(|l| matches!(l, CatLine::Op { .. }))
        .count();
    let (role, label) = if picker {
        (Role::Dialog, "Add operation")
    } else {
        (Role::Region, "Operations")
    };
    let mut node = NodeSpec::new(slot("catalog"), role, TreeText::hexe(label))
        .context(ctx(Context::TransmuterCatalog))
        .value(TreeText::hexe(format!(
            "{} of {}",
            // A favourite is listed twice and counts once.
            total_ops - favourites.min(total_ops),
            v.ops().len()
        )));
    if picker {
        node = node.state(NodeState::MODAL);
    }
    let q = v.catalog_query().text();
    let mut search = NodeSpec::new(slot("search"), Role::TextInput, TreeText::hexe("Search"));
    if !q.is_empty() {
        search = search.value(TreeText::hexe(q.to_owned()));
    }
    node = node.child(search);

    // The rows drawn: from the first line shown, as many as the last
    // frame's list had room for (all of them before the first frame).
    let rows = v
        .catalog_area
        .map_or(usize::MAX, |r| usize::from(r.height.max(1)));
    let top = v.catalog_top().min(lines.len().saturating_sub(1));
    let first_op = lines
        .iter()
        .take(top)
        .filter(|l| matches!(l, CatLine::Op { .. }))
        .count();
    let mut list = NodeSpec::new(
        slot("operations"),
        Role::ListBox,
        TreeText::hexe("Operations"),
    )
    .count(Count {
        total: total_ops as u64,
        first_shown: first_op as u64,
    });
    let sel = v.catalog_sel();
    let mut op_index = first_op;
    for l in lines.iter().skip(top).take(rows) {
        let CatLine::Op { entry, .. } = l else {
            continue;
        };
        let title = if entry.plugin {
            TreeText::plugin(
                hexe_core::ops::plugin_of(&entry.id).unwrap_or(""),
                entry.title.clone(),
            )
        } else {
            TreeText::hexe(entry.title.clone())
        };
        // A row keeps the list's own gestures (select, add on a second
        // press, drag into the recipe); its action is the same add without
        // the pointer.
        let in_favourites = op_index < favourites;
        let id = row_id(base, &entry.id, in_favourites);
        let mut row = NodeSpec::new(
            row_key(&entry.id, in_favourites),
            Role::ListBoxOption,
            TreeText::hexe("Operation"),
        )
        .value(title);
        if let Some(op) = super::cmd::add_for(entry) {
            let after = v.selected().and_then(|s| u16::try_from(s).ok());
            row = row.action(act(
                resolve,
                id,
                "Add to the recipe",
                click(Click::AddAt { op, after }),
                ActionKind::Secondary,
            ));
            let on = v.is_favourite(&entry.id);
            let star = act(
                resolve,
                id.child(&star_key()),
                if on {
                    "Remove from favourites"
                } else {
                    "Add to favourites"
                },
                click(Click::Fav(op)),
                ActionKind::Primary,
            );
            row = row.child(
                NodeSpec::new(star_key(), Role::CheckBox, TreeText::hexe("Favourite"))
                    .value(TreeText::hexe(if on { "on" } else { "off" }))
                    .action(star),
            );
        }
        if op_index == sel {
            row = row.state(NodeState::SELECTED);
        }
        list = list.child(row);
        op_index += 1;
    }
    if focused {
        list = list.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
    } else {
        list = list.state(NodeState::FOCUSABLE);
    }
    node.child(list)
}

/// The Recipe pane.
fn recipe(
    v: &RecipeView,
    holder: Holder,
    form: Form,
    hidden: bool,
    resolve: &mut Resolve,
) -> NodeSpec {
    let n = v.recipe().operations.len();
    let pane_focused = holder == Holder::Pane(RECIPE);
    let form_view = v.form_view();
    let args_focused = pane_focused && form_view.is_some_and(|f| f.focused);
    let mut pane = NodeSpec::new(slot("recipe"), Role::Region, TreeText::hexe("Recipe"))
        .value(TreeText::hexe(super::steps_word(n)));
    if hidden && !pane_focused {
        pane = pane.state(NodeState::HIDDEN);
    }
    let rid = Ids::recipe();
    if v.recipe()
        .description
        .as_deref()
        .is_some_and(|d| !d.is_empty())
    {
        let a = act(
            resolve,
            rid.child(&slot("description")),
            "Edit details",
            click(Click::Description),
            ActionKind::Primary,
        );
        pane = pane.child(
            NodeSpec::new(
                slot("description"),
                Role::Button,
                TreeText::hexe("Description"),
            )
            .value(untrusted(v.recipe().description.as_deref().unwrap_or("")))
            .action(a),
        );
    }
    if form == Form::Decks {
        let a = act(
            resolve,
            rid.child(&slot("show-input")),
            "Show Input",
            click(Click::Show(INPUT as u8)),
            ActionKind::Primary,
        );
        pane = pane.child(
            NodeSpec::new(slot("show-input"), Role::Button, TreeText::hexe("Input")).action(a),
        );
    }

    let rows = v.rows();
    let states = v.states();
    let run = v.own_run();
    let mut list = NodeSpec::new(slot("list"), Role::List, TreeText::hexe("Steps"))
        .context(ctx(Context::List))
        .count(Count {
            total: n as u64,
            first_shown: 0,
        });
    let mut row_focused = false;
    for (i, op) in v.recipe().operations.iter().enumerate() {
        let id = Ids::step(i);
        let row = rows.get(i);
        let title = match row {
            Some(r) if r.comment => untrusted(&r.title),
            Some(r) => match &r.plugin {
                Some(p) => TreeText::plugin(p.clone(), r.title.clone()),
                None => TreeText::hexe(r.title.clone()),
            },
            None => TreeText::hexe(op.op.clone()),
        };
        let mut item = NodeSpec::new(
            ordinal(i),
            Role::ListItem,
            TreeText::hexe(format!("Step {}", i + 1)),
        )
        .value(title);
        if let Some(r) = row.filter(|r| !r.summary.is_empty()) {
            item = item.description(untrusted(&r.summary));
        }
        let mut state = NodeState::FOCUSABLE;
        if v.selected() == Some(i) {
            state |= NodeState::SELECTED;
            if pane_focused && !args_focused {
                state |= NodeState::FOCUSED;
                row_focused = true;
            }
        }
        if form_view.is_some_and(|f| f.step == i) {
            state |= NodeState::EXPANDED;
        }
        if states
            .get(i)
            .is_some_and(|s| s.glyph == model::Glyph::Failed)
        {
            state |= NodeState::INVALID;
        }
        item = item.state(state);
        let s16 = u16::try_from(i).unwrap_or(u16::MAX);
        let mut parts = vec![
            (StepPart::Grip, Role::Button, "Move"),
            (StepPart::Switch, Role::CheckBox, "On"),
            (StepPart::Title, Role::Button, "Edit"),
            (StepPart::Problem, Role::Button, "Problem"),
        ];
        if let Some(wait) = super::render::step_waits(v, run, i, &states) {
            item = item.child(NodeSpec::new(
                slot("waiting"),
                Role::Label,
                TreeText::hexe(wait),
            ));
        }
        if super::render::step_value(v, run, i, &states).is_some() {
            parts.push((StepPart::Value, Role::Button, "Show the whole value"));
        }
        for (part, role, label) in parts {
            let key = step_part(part);
            let a = act(
                resolve,
                id.child(&slot(key)),
                label,
                click(Click::Step { step: s16, part }),
                ActionKind::Primary,
            );
            let mut b = NodeSpec::new(slot(key), role, TreeText::hexe(label)).action(a);
            if part == StepPart::Switch {
                b = b.value(TreeText::hexe(if op.enabled { "on" } else { "off" }));
            }
            if part == StepPart::Value && states.get(i).is_some_and(|s| s.stale) {
                b = b.value(TreeText::hexe("old"));
            }
            item = item.child(b);
        }
        // What dragging the row does, without the pointer (the role's).
        for (m, key, label) in crate::ui::roles::reorder::moves(i, n) {
            let c = match m {
                ItemMove::Up | ItemMove::Down => Click::Move {
                    step: s16,
                    up: m == ItemMove::Up,
                },
                ItemMove::Out => Click::Step {
                    step: s16,
                    part: StepPart::Delete,
                },
            };
            let a = act(
                resolve,
                id.child(&slot(key)),
                label,
                click(c),
                ActionKind::Primary,
            );
            item =
                item.child(NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label)).action(a));
        }
        list = list.child(item);
    }
    let mut state = NodeState::FOCUSABLE;
    if pane_focused && !args_focused && !row_focused {
        state |= NodeState::FOCUSED;
    }
    list = list.state(state);
    pane = pane.child(
        NodeSpec::new(slot("steps"), Role::Group, TreeText::hexe("Steps"))
            .context(ctx(Context::TransmuterSteps))
            .child(list),
    );
    if let Some(f) = form_view {
        pane = pane.child(args(v, f, args_focused, resolve));
    }
    if !v.page_on() {
        let a = act(
            resolve,
            Ids::add_step(),
            "Add step",
            rc(RecipeCmd::AddOp),
            ActionKind::Primary,
        );
        pane = pane
            .child(NodeSpec::new(slot("add"), Role::Button, TreeText::hexe("Add step")).action(a));
    }
    pane
}

/// The expanded step's arguments.
fn args(v: &RecipeView, f: super::FormView<'_>, focused: bool, resolve: &mut Resolve) -> NodeSpec {
    let mut group = NodeSpec::new(slot("args"), Role::Group, TreeText::hexe("Arguments"))
        .value(TreeText::hexe(format!("step {}", f.step + 1)))
        .context(ctx(Context::TransmuterArgs))
        .state(if focused {
            NodeState::FOCUSABLE | NodeState::FOCUSED
        } else {
            NodeState::FOCUSABLE
        });
    if let Some(n) = f.note {
        group = group.description(TreeText::hexe(n.to_owned()));
    }
    let Some(op) = v.recipe().operations.get(f.step) else {
        return group;
    };
    let gid = Ids::recipe().child(&slot("args"));
    let s16 = u16::try_from(f.step).unwrap_or(u16::MAX);
    for (k, (spec, value)) in model::fields(v.ops(), op).into_iter().enumerate() {
        let k8 = u8::try_from(k).unwrap_or(u8::MAX);
        let key = owned(format!("field-{k}"));
        let fid = gid.child(&key);
        let part = |p| {
            click(Click::Field {
                step: s16,
                field: k8,
                part: p,
            })
        };
        let kind = hexe_core::field::FieldSpec::from(&spec).kind;
        // Rule 12: a path argument is a `Field(Path)` and completes on Tab.
        let is_path = matches!(kind, hexe_core::field::FieldKind::Path { .. });
        let a = act(
            resolve,
            fid,
            "Edit argument",
            part(FieldPart::Value),
            ActionKind::Primary,
        );
        let mut field = NodeSpec::new(key, Role::Field(kind), TreeText::hexe(spec.label)).action(a);
        let placeholder = value
            .as_ref()
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key(hexe_core::ops::SECRET_PLACEHOLDER));
        let missing = value.is_none() && spec.required;
        if spec.secret {
            field = field.value(TreeText::hexe(if value.is_some() && !placeholder {
                "set"
            } else {
                "unset"
            }));
        } else if !missing {
            field = field.value(untrusted(&model::value_text(&spec, value.as_ref())));
        }
        let mut state = NodeState::FOCUSABLE;
        if focused && f.field == k {
            state |= NodeState::FOCUSED;
        }
        if missing || placeholder {
            state |= NodeState::INVALID;
            field = field.description(TreeText::hexe("fill in"));
        }
        field = field.state(state);
        let mut extra: Vec<(FieldPart, &'static str)> = Vec::new();
        match spec.kind {
            hexe_core::ops::ArgKind::Choice { .. } => {
                extra.push((FieldPart::Prev, "Previous choice"));
                extra.push((FieldPart::Next, "Next choice"));
            }
            hexe_core::ops::ArgKind::Bytes { formats, .. } if formats.len() > 1 => {
                extra.push((FieldPart::Format, "Format"));
            }
            hexe_core::ops::ArgKind::Toggle { .. } => extra.push((FieldPart::Format, "Option")),
            _ => {}
        }
        if spec.secret && value.is_some() && !placeholder {
            extra.push((
                FieldPart::Reveal,
                if f.revealed { "Hide" } else { "Reveal" },
            ));
        }
        if spec.random_len.is_some() {
            extra.push((FieldPart::Random, "Random"));
        }
        for (p, label) in extra {
            let Some(ck) = field_part(p) else { continue };
            let a = act(
                resolve,
                fid.child(&slot(ck)),
                label,
                part(p),
                ActionKind::Primary,
            );
            field =
                field.child(NodeSpec::new(slot(ck), Role::Button, TreeText::hexe(label)).action(a));
        }
        if is_path {
            // Rule 12 (QA-3069): the role's completion on the node, and
            // what the focused field's last Tab found as its note.
            if focused && f.field == k {
                if let (Some(input), Some(c)) = (f.input, f.complete) {
                    field = crate::ui::roles::field::with_note(field, c.note(input.text()));
                }
            }
            field = crate::ui::roles::field::with_complete(field, fid, resolve);
        }
        group = group.child(field);
    }
    group
}

/// Input.
fn input(
    v: &RecipeView,
    holder: Holder,
    form: Form,
    hidden: bool,
    resolve: &mut Resolve,
) -> NodeSpec {
    let focused = holder == Holder::Pane(INPUT);
    let n = v.input_bytes().len();
    let mut state = NodeState::FOCUSABLE;
    // A field of the find bar has the keys: the bar's node is the focus.
    if focused && !v.bar_typing(INPUT) {
        state |= NodeState::FOCUSED;
    }
    if hidden && !focused {
        state |= NodeState::HIDDEN;
    }
    let mut node = NodeSpec::new(
        slot("input"),
        Role::MultilineTextInput,
        TreeText::hexe("Input"),
    )
    .context(ctx(pane_context(v, INPUT)))
    .state(state);
    if n > 0 {
        node = node.value(TreeText::hexe(super::size(n)));
    }
    if form == Form::Decks {
        let a = act(
            resolve,
            Ids::input().child(&slot("show-recipe")),
            "Show Recipe",
            click(Click::Show(RECIPE as u8)),
            ActionKind::Primary,
        );
        node = node.child(
            NodeSpec::new(slot("show-recipe"), Role::Button, TreeText::hexe("Recipe")).action(a),
        );
    }
    with_bar(v, INPUT, node, Ids::input(), focused, resolve)
}

/// `node` with its find bar (the message role's), when it has one.
/// The editor's context, or the find bar's while a field of it is typed in.
fn pane_context(v: &RecipeView, pane: usize) -> Context {
    if v.bar_typing(pane) {
        Context::TextInput
    } else {
        Context::Editor
    }
}

fn with_bar(
    v: &RecipeView,
    pane: usize,
    mut node: NodeSpec,
    id: NodeId,
    focused: bool,
    resolve: &mut Resolve,
) -> NodeSpec {
    use crate::ui::roles::message::find;
    if let Some((f, meta)) = v.bar(pane) {
        let out = pane == OUTPUT;
        for c in find::nodes(f, &meta, id, focused, out, !out, resolve) {
            node = node.child(c);
        }
    }
    node
}

/// Output's rule buttons as the view has them now: key, label, action.
pub(super) fn output_buttons(v: &RecipeView) -> Vec<(&'static str, &'static str, Action)> {
    let mut out = Vec::new();
    if v.running_for().is_some() || v.baking() {
        out.push(("cancel", "Cancel bake", rc(RecipeCmd::Cancel)));
    } else if v.stale() {
        out.push(("bake", "Bake now", rc(RecipeCmd::Bake)));
    }
    if let Some(p) = v.preview() {
        if v.branch_total(p.step) > 0 {
            out.push(("prev", "Previous branch", rc(RecipeCmd::BranchPrev)));
            out.push(("branch", "Branch", rc(RecipeCmd::BranchNext)));
            out.push(("next", "Next branch", rc(RecipeCmd::BranchNext)));
        }
        out.push(("final", "Final output", click(Click::Final)));
    }
    if !v.output_bytes().is_empty() {
        out.push(("copy", "Copy output", rc(RecipeCmd::CopyOutput)));
    }
    out.push(("text", "Text", click(Click::OutputHex(false))));
    out.push(("hex", "Hex", click(Click::OutputHex(true))));
    out
}

/// Output.
fn output(v: &RecipeView, holder: Holder, hidden: bool, resolve: &mut Resolve) -> NodeSpec {
    let focused = holder == Holder::Pane(OUTPUT);
    let mut state = NodeState::FOCUSABLE | NodeState::READ_ONLY;
    // A field of the find bar has the keys: the bar's node is the focus.
    if focused && !v.bar_typing(OUTPUT) {
        state |= NodeState::FOCUSED;
    }
    if hidden && !focused {
        state |= NodeState::HIDDEN;
    }
    if v.baking() {
        state |= NodeState::BUSY;
    }
    let node = NodeSpec::new(slot("output"), Role::Document, TreeText::hexe("Output"))
        .context(ctx(Context::Editor))
        .value(TreeText::hexe({
            let t = super::render::output_title(v);
            t.strip_prefix("Output · ").map_or(t.clone(), str::to_owned)
        }))
        .state(state);
    let hex = v.out_view() == super::OutView::Hex;
    let bar_id = Ids::output().child(&slot("bar"));
    let mut bar = NodeSpec::new(slot("bar"), Role::Toolbar, TreeText::hexe("Output actions"));
    for (key, label, action) in output_buttons(v) {
        let a = act(
            resolve,
            bar_id.child(&slot(key)),
            label,
            action,
            ActionKind::Primary,
        );
        let mut b = NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label)).action(a);
        if (key == "hex" && hex) || (key == "text" && !hex) {
            b = b.state(NodeState::SELECTED);
        }
        bar = bar.child(b);
    }
    with_bar(v, OUTPUT, node.child(bar), Ids::output(), focused, resolve)
}

/// A dialog (save, open, details, share, import…).
fn dialog(d: &Dialog, focused: bool, resolve: &mut Resolve) -> NodeSpec {
    let did = Ids::dialog();
    let mut node = NodeSpec::new(slot("dialog"), Role::Dialog, TreeText::hexe("Dialog"))
        .value(untrusted(&d.title()))
        .context(ctx(Context::TextInput));
    let mut state = NodeState::MODAL;
    if focused {
        state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
    }
    node = node.state(state);
    for (n, (label, input)) in d.fields().iter().enumerate() {
        let key = owned(format!("field-{n}"));
        let a = act(
            resolve,
            did.child(&key),
            "Edit",
            click(Click::Dialog(DialogPart::Field(
                u8::try_from(n).unwrap_or(u8::MAX),
            ))),
            ActionKind::Primary,
        );
        let mut f = NodeSpec::new(key, Role::TextInput, TreeText::hexe(*label)).action(a);
        if !input.text().is_empty() {
            f = f.value(untrusted(input.text()));
        }
        node = node.child(f);
    }
    if d.kind == DialogKind::Open {
        let rows = d.open_rows();
        let mut list =
            NodeSpec::new(slot("rows"), Role::ListBox, TreeText::hexe("Recipes")).count(Count {
                total: rows.len() as u64,
                first_shown: 0,
            });
        for (n, e) in rows.iter().take(10).enumerate() {
            let a = act(
                resolve,
                did.child(&slot("rows")).child(&ordinal(n)),
                "Select",
                click(Click::Dialog(DialogPart::Row(
                    u16::try_from(n).unwrap_or(u16::MAX),
                ))),
                ActionKind::Primary,
            );
            let text = match &e.recipe {
                Ok(s) => s.name.clone(),
                Err(_) => e.file_name.clone(),
            };
            let mut row = NodeSpec::new(ordinal(n), Role::ListBoxOption, TreeText::hexe("Recipe"))
                .value(untrusted(&text))
                .action(a);
            if e.recipe.is_err() {
                row = row.state(NodeState::INVALID);
            }
            if d.open_sel() == Some(n) {
                row = row.state(NodeState::SELECTED);
            }
            list = list.child(row);
        }
        node = node.child(list);
    }
    if d.has_check() {
        let a = act(
            resolve,
            did.child(&slot("check")),
            "Include secrets",
            click(Click::Dialog(DialogPart::Check)),
            ActionKind::Primary,
        );
        node = node.child(
            NodeSpec::new(
                slot("check"),
                Role::CheckBox,
                TreeText::hexe("Include secrets"),
            )
            .value(TreeText::hexe(if d.check { "on" } else { "off" }))
            .action(a),
        );
    }
    for (part, label) in [
        (DialogPart::Confirm, d.confirm_label()),
        (DialogPart::Cancel, "Cancel"),
    ] {
        let key = dialog_part(part);
        let a = act(
            resolve,
            did.child(&key),
            label,
            click(Click::Dialog(part)),
            ActionKind::Primary,
        );
        node = node.child(NodeSpec::new(key, Role::Button, TreeText::hexe(label)).action(a));
    }
    node
}

/// The Suggest recipe overlay.
fn suggest(sg: &Suggest, focused: bool, resolve: &mut Resolve) -> NodeSpec {
    let sid = Ids::suggest();
    let mut node = NodeSpec::new(
        slot("suggest"),
        Role::Dialog,
        TreeText::hexe("Suggest recipe"),
    )
    .context(ctx(Context::TextInput));
    let mut state = NodeState::MODAL;
    if focused {
        state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
    }
    node = node.state(state);
    let a = act(
        resolve,
        sid.child(&slot("crib")),
        "Edit",
        click(Click::Suggest(DialogPart::Field(0))),
        ActionKind::Primary,
    );
    node =
        node.child(NodeSpec::new(slot("crib"), Role::TextInput, TreeText::hexe("Crib")).action(a));
    let a = act(
        resolve,
        sid.child(&slot("intensive")),
        "Intensive",
        click(Click::Suggest(DialogPart::Check)),
        ActionKind::Primary,
    );
    node = node.child(
        NodeSpec::new(
            slot("intensive"),
            Role::CheckBox,
            TreeText::hexe("Intensive"),
        )
        .value(TreeText::hexe(if sg.intensive { "on" } else { "off" }))
        .action(a),
    );
    let rows = sg.rows();
    let mut list = NodeSpec::new(
        slot("candidates"),
        Role::ListBox,
        TreeText::hexe("Candidates"),
    )
    .count(Count {
        total: rows.len() as u64,
        first_shown: 0,
    });
    for (n, c) in rows.iter().enumerate().take(50) {
        let a = act(
            resolve,
            sid.child(&slot("candidates")).child(&ordinal(n)),
            "Select",
            click(Click::Suggest(DialogPart::Row(
                u16::try_from(n).unwrap_or(u16::MAX),
            ))),
            ActionKind::Primary,
        );
        let mut row = NodeSpec::new(ordinal(n), Role::ListBoxOption, TreeText::hexe("Candidate"))
            .value(untrusted(&hexe_core::ops::magic::steps_text(&c.steps)))
            .action(a);
        if n == sg.sel {
            row = row.state(NodeState::SELECTED);
        }
        list = list.child(row);
    }
    node = node.child(list);
    for (part, label) in [
        (DialogPart::Confirm, "Insert"),
        (DialogPart::Cancel, "Close"),
    ] {
        let key = suggest_part(part);
        let a = act(
            resolve,
            sid.child(&key),
            label,
            click(Click::Suggest(part)),
            ActionKind::Primary,
        );
        let mut b = NodeSpec::new(key, Role::Button, TreeText::hexe(label)).action(a);
        if part == DialogPart::Confirm && sg.selected().is_none() {
            b = b.state(NodeState::DISABLED);
        }
        node = node.child(b);
    }
    node
}
