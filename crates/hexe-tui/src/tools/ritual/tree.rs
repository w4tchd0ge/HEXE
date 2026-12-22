//! Ritual as a semantic tree (ST5, `docs/arch/semantic-tree.md` §16
//! WP-T5, schema in `docs/ux/ritual.md` "Tree schema"): a pure function of
//! Ritual's state. Under the window root sits `Place(ritual)` (context
//! `ritual`) with the attack tabs, the view strip, the attack bar, the
//! shown view's target row and one `Region` per pane, then the open text
//! field (rename, target, a form value) as a `MODAL` `TextInput`.
//!
//! The same builder makes the dispatcher's tree ([`lens_tree`]: rows
//! around each selection) and the frame's ([`build`] with the windows and
//! columns the frame draws, the rest `HIDDEN`), so the drawing reads its
//! pane titles, the attack bar's state and the progress line from the
//! nodes and places each click region as its node with the press it
//! always had.
//!
//! **Chain.** No region carries a context except Results' table pane
//! (`results`); each pane's inner node carries the pane's own (`editor` for
//! the template and the two viewers, `list` for the lists and forms), so
//! the focus path's chain is [`ToolView::focus_chain`] exactly (pinned in
//! the tests): `list` → `results` → `ritual` on the table, `editor` →
//! `ritual` on the template, `text_input` → `ritual` while a field is open.
//!
//! **Keys.** An attack tab is `attack-<id>`; a position is its byte span
//! (`NodeKey::Insertion`); a form row is its field (`set`, `item(3)`, …;
//! notes and headings `note-<row>`); a result row `result-<index>` (the
//! base request `baseline`).
//!
//! **Origins (§12).** Template text (tab titles from the request line,
//! position names, message summaries) and response-derived cells
//! (extracts, the Response title's detail) are the target's
//! (`Origin::Target`). **Nothing here is offered to agents**: every action
//! is `Never` (`shell::tree::exposure`); Start, Pause, Cancel, the points
//! and every form step change or send an attack, and `a11y::allow` lists
//! none of them (pinned in the tests).

use std::borrow::Cow;

use hexe_core::tree::{
    ActionKind, ActionName, ContextName, Count, NodeAction, NodeId, NodeKey, NodeSpec, NodeState,
    Role, TreeText,
};

use super::actions::{ResultFilter, RitualCmd, RitualView};
use super::form::{Field, Look};
use super::render::{self, Col};
use super::{
    point_parts, Ritual, Tab, FIRST_POINT, FORM, POINTS, REQUEST, RESPONSE, TABLE, TEMPLATE,
};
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

/// The rows a frame shows: `(first, how many)` of the shown form's rows
/// and of the results; the results columns drawn (`None`: every column,
/// the dispatcher's tree); Response title glyphs plain.
#[derive(Debug, Clone, Default)]
pub(super) struct Windows {
    pub form: (usize, usize),
    pub results: (usize, usize),
    pub columns: Option<Vec<Col>>,
    pub plain: bool,
}

/// Node ids the drawing places.
pub(super) struct Ids;

impl Ids {
    /// `Place(ritual)`.
    pub fn place() -> NodeId {
        NodeId::root(&crate::dispatch::root_key()).child(&slot("ritual"))
    }
    /// The open text field (rename, target, form value).
    pub fn input() -> NodeId {
        Self::place().child(&slot("input"))
    }
    /// The view strip's tab for `v`.
    pub fn view(v: RitualView) -> NodeId {
        Self::place().child(&slot("views")).child(&view_key(v))
    }
    /// The attack bar's button running `cmd`.
    pub fn bar_button(cmd: RitualCmd) -> NodeId {
        Self::place().child(&slot("attack")).child(&bar_key(cmd))
    }
    /// The target row.
    pub fn target() -> NodeId {
        Self::place().child(&slot("target"))
    }
    /// Pane `pane`'s region in view `v`.
    pub fn pane(v: RitualView, pane: usize) -> NodeId {
        Self::place().child(&slot(pane_key(v, pane)))
    }
    /// The Positions view's template (a message node).
    pub fn template() -> NodeId {
        Self::pane(RitualView::Positions, TEMPLATE).child(&slot("editor"))
    }
    /// The Results view's message viewer in pane `pane`.
    pub fn viewer(pane: usize) -> NodeId {
        Self::pane(RitualView::Results, pane).child(&slot("viewer"))
    }
    /// The positions list.
    fn points_list() -> NodeId {
        Self::pane(RitualView::Positions, POINTS).child(&slot("list"))
    }
    /// Positions row `row` (attack type, encode all, then the points).
    pub fn point_row(t: &Tab, row: usize) -> NodeId {
        Self::points_list().child(&point_row_key(t, row))
    }
    /// The `‹` (`fwd` false) or `›` mark of positions row `row`.
    pub fn point_step(t: &Tab, row: usize, fwd: bool) -> NodeId {
        Self::point_row(t, row).child(&step_key(fwd))
    }
    /// The point buttons (Add, Clear, Auto) by command.
    pub fn point_button(cmd: RitualCmd) -> NodeId {
        Self::pane(RitualView::Positions, POINTS)
            .child(&slot("actions"))
            .child(&point_button_key(cmd))
    }
    /// The shown form's list.
    fn form_list(v: RitualView) -> NodeId {
        Self::pane(v, FORM).child(&slot("list"))
    }
    /// The shown form's row keyed by `field` at `k`.
    pub fn form_row(v: RitualView, field: Field, k: usize) -> NodeId {
        Self::form_list(v).child(&form_key(field, k))
    }
    /// The `‹` / `›` mark of a form row.
    pub fn form_step(v: RitualView, field: Field, k: usize, fwd: bool) -> NodeId {
        Self::form_row(v, field, k).child(&step_key(fwd))
    }
    /// The results table.
    fn table() -> NodeId {
        Self::pane(RitualView::Results, TABLE).child(&slot("table"))
    }
    /// The heading of column `c`.
    pub fn heading(c: Col) -> NodeId {
        Self::table()
            .child(&crate::ui::roles::table::header_key())
            .child(&col_key(c))
    }
    /// The result row of `row`.
    pub fn result(row: &hexe_core::ritual::AttackResult) -> NodeId {
        Self::table().child(&result_key(row))
    }
    /// The Interactions cell of `row`.
    pub fn interactions(row: &hexe_core::ritual::AttackResult) -> NodeId {
        Self::result(row).child(&col_key(Col::Interactions))
    }
    /// The filter chip `f` (`None`: clear).
    pub fn chip(f: Option<ResultFilter>) -> NodeId {
        Self::pane(RitualView::Results, TABLE)
            .child(&slot("filters"))
            .child(&chip_key(f))
    }
}

fn view_key(v: RitualView) -> NodeKey {
    slot(match v {
        RitualView::Positions => "positions",
        RitualView::Payloads => "payloads",
        RitualView::Options => "options",
        RitualView::Results => "results",
    })
}

fn bar_key(cmd: RitualCmd) -> NodeKey {
    slot(match cmd {
        RitualCmd::PauseResume => "pause",
        RitualCmd::Cancel => "cancel",
        _ => "start",
    })
}

/// The region key of pane `pane` in view `v`.
fn pane_key(v: RitualView, pane: usize) -> &'static str {
    match (v, pane) {
        (RitualView::Positions, TEMPLATE) => "template",
        (RitualView::Positions, _) => "positions",
        (RitualView::Payloads, _) => "payloads",
        (RitualView::Options, _) => "options",
        (RitualView::Results, TABLE) => "results",
        (RitualView::Results, REQUEST) => "request",
        (RitualView::Results, _) => "response",
    }
}

fn point_row_key(t: &Tab, row: usize) -> NodeKey {
    match row {
        0 => slot("attack-type"),
        r if r < FIRST_POINT => slot("encode-all"),
        r => t.points.iter().nth(r - FIRST_POINT).map_or_else(
            || NodeKey::Ordinal(u32::try_from(r).unwrap_or(u32::MAX)),
            |p| NodeKey::Insertion {
                start: u32::try_from(p.span.start).unwrap_or(u32::MAX),
                end: u32::try_from(p.span.end).unwrap_or(u32::MAX),
            },
        ),
    }
}

fn step_key(fwd: bool) -> NodeKey {
    slot(if fwd { "next" } else { "previous" })
}

fn point_button_key(cmd: RitualCmd) -> NodeKey {
    slot(match cmd {
        RitualCmd::ClearPoints => "clear",
        RitualCmd::AutoPoints => "auto",
        _ => "add",
    })
}

fn form_key(field: Field, k: usize) -> NodeKey {
    if field == Field::Note {
        return owned(format!("note-{k}"));
    }
    owned(format!("{field:?}").to_lowercase())
}

/// A results column's key.
pub(super) fn col_key(c: Col) -> NodeKey {
    match c {
        Col::Grep(g) => owned(format!("match-{}", g + 1)),
        other => slot(match other {
            Col::Index => "index",
            Col::Payload => "payload",
            Col::Status => "status",
            Col::Length => "length",
            Col::Words => "words",
            Col::Lines => "lines",
            Col::Diff => "diff",
            Col::Signal => "signal",
            Col::Time => "time",
            Col::Error => "error",
            Col::Extract => "extract",
            _ => "interactions",
        }),
    }
}

fn result_key(row: &hexe_core::ritual::AttackResult) -> NodeKey {
    if row.baseline {
        slot("baseline")
    } else {
        owned(format!("result-{}", row.index))
    }
}

fn chip_key(f: Option<ResultFilter>) -> NodeKey {
    match f {
        Some(f) => owned(format!("filter-{}", f.label())),
        None => slot("clear"),
    }
}

/// Cells a payload cell gets in the tree (no column to fit).
const TREE_CELLS: u16 = 200;

/// The tree and its resolve table.
pub(super) struct Built {
    /// `Place(ritual)`.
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
    cmd: RitualCmd,
) -> NodeSpec {
    NodeSpec::new(key, Role::Button, TreeText::hexe(label.to_owned())).action(act(
        resolve,
        id,
        Action::Ritual(cmd),
        ActionKind::Primary,
    ))
}

/// The `‹` / `›` buttons of a stepped value under node `id`.
fn steps(
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    id: NodeId,
    cmd: impl Fn(bool) -> RitualCmd,
) -> [NodeSpec; 2] {
    [false, true].map(|fwd| {
        let key = step_key(fwd);
        button(
            resolve,
            key.clone(),
            id.child(&key),
            if fwd { "Next" } else { "Previous" },
            cmd(fwd),
        )
    })
}

/// The Template pane's title (`Template · 2 ¤ · from the browser`).
pub(super) fn template_title(t: &Tab) -> String {
    let mut title = match t.points.len() {
        0 => "Template".to_owned(),
        n => format!("Template · {n} ¤"),
    };
    // BX5: a template HEXE's browser gave says so (HEXE's words and the
    // kind only; no page text).
    if let Some(from) = &t.from_browser {
        title = format!("{title} · {from}");
    }
    title
}

/// The Payloads / Options pane's title.
pub(super) fn form_title(t: &Tab) -> String {
    match t.view {
        RitualView::Payloads => {
            format!("Payloads · {}", t.setup.estimate(t.points.len()).label())
        }
        _ => "Options".to_owned(),
    }
}

/// The Results pane's title (`Results · 12 of 300 · 2 marked`).
pub(super) fn results_title(t: &Tab) -> String {
    use super::setup::thousands;
    let res = &t.results;
    let mut title = if res.filtered() {
        format!(
            "Results · {} of {}",
            thousands(res.shown_requests() as u64),
            thousands(res.requests() as u64)
        )
    } else {
        "Results".to_owned()
    };
    if res.marked() > 0 {
        title.push_str(&format!(" · {} marked", res.marked()));
    }
    title
}

/// Builds Ritual's place. `show_focus`: mark the focused node `FOCUSED`
/// (the dispatcher always does; an overlay hides the mark only).
pub(super) fn build(r: &Ritual, w: &Windows, show_focus: bool) -> Built {
    let mut resolve = Vec::new();
    let mut place = NodeSpec::new(
        slot("ritual"),
        Role::Place(Cow::Borrowed("ritual")),
        TreeText::hexe("Ritual"),
    )
    .context(ctx(Context::Ritual));
    let editing = r.rename.is_some()
        || r.target_edit.is_some()
        || r.tab().is_some_and(|t| {
            t.forms.iter().any(|f| f.edit.is_some())
                && matches!(t.view, RitualView::Payloads | RitualView::Options)
        });
    let focus = r.panes().focus();
    let on = |pane: usize| show_focus && !editing && focus == pane;

    // The attack tabs (drawn by the shell's context line).
    let mut tabs =
        NodeSpec::new(slot("attacks"), Role::TabList, TreeText::hexe("Attacks")).count(Count {
            total: r.tabs.len() as u64,
            first_shown: 0,
        });
    let tabs_id = Ids::place().child(&slot("attacks"));
    for (i, t) in r.tabs.iter().enumerate() {
        let key = owned(format!("attack-{}", t.id));
        let id = tabs_id.child(&key);
        let label = if t.name.is_some() {
            TreeText::hexe(t.title())
        } else {
            TreeText::target(t.title())
        };
        let mut tab = NodeSpec::new(key, Role::Tab, TreeText::hexe(format!("#{}", t.id)))
            .value(label)
            .action(act(
                &mut resolve,
                id,
                Action::Ritual(RitualCmd::SelectTab(i)),
                ActionKind::Primary,
            ));
        if i == r.active {
            tab = tab.state(NodeState::SELECTED);
        }
        tabs = tabs.child(tab);
    }
    tabs = tabs.child(button(
        &mut resolve,
        slot("new"),
        tabs_id.child(&slot("new")),
        "New attack",
        RitualCmd::TabNew,
    ));
    place = place.child(tabs);

    let Some(t) = r.tab() else {
        // No attack: the shared Bench empty state stands for the panes.
        for (i, spec) in r.panes().specs().iter().enumerate() {
            let key = pane_key(RitualView::Positions, i);
            let inner = NodeSpec::new(
                slot(if i == TEMPLATE { "editor" } else { "list" }),
                if i == TEMPLATE {
                    Role::Document
                } else {
                    Role::List
                },
                TreeText::hexe(spec.title),
            )
            .context(ctx(spec.context))
            .state(focusable(on(i)));
            place = place.child(
                NodeSpec::new(slot(key), Role::Region, TreeText::hexe(spec.title))
                    .value(TreeText::hexe("No attack"))
                    .child(inner),
            );
        }
        place = place.value(TreeText::hexe("no attack"));
        return Built {
            spec: place,
            resolve,
        };
    };
    place = place.value(TreeText::hexe(t.view.title()));

    // The view strip.
    let mut views = NodeSpec::new(slot("views"), Role::TabList, TreeText::hexe("Views"));
    for v in RitualView::ALL {
        let mut tab = NodeSpec::new(view_key(v), Role::Tab, TreeText::hexe(v.title())).action(act(
            &mut resolve,
            Ids::view(v),
            Action::Ritual(RitualCmd::Show(v)),
            ActionKind::Primary,
        ));
        if v == RitualView::Results && t.results.requests() > 0 {
            tab = tab.value(TreeText::hexe(super::setup::thousands(
                t.results.requests() as u64,
            )));
        }
        if v == t.view {
            tab = tab.state(NodeState::SELECTED);
        }
        views = views.child(tab);
    }
    place = place.child(views);

    // The attack bar: its state and its buttons.
    let bar = render::attack_bar(t);
    let mut attack = NodeSpec::new(slot("attack"), Role::Toolbar, TreeText::hexe("Attack")).child(
        NodeSpec::new(slot("state"), Role::Status, TreeText::hexe("State"))
            .value(TreeText::hexe(bar.state.clone())),
    );
    for (label, cmd) in &bar.buttons {
        attack = attack.child(button(
            &mut resolve,
            bar_key(*cmd),
            Ids::bar_button(*cmd),
            label,
            *cmd,
        ));
    }
    place = place.child(attack);

    let region = |pane: usize, label: &str, title: String| {
        let mut n = NodeSpec::new(
            slot(pane_key(t.view, pane)),
            Role::Region,
            TreeText::hexe(label.to_owned()),
        )
        .state(NodeState::FOCUSABLE);
        if title != label {
            n = n.value(TreeText::hexe(title));
        }
        n
    };

    match t.view {
        RitualView::Positions => {
            // The target row.
            let mut target = NodeSpec::new(slot("target"), Role::Button, TreeText::hexe("Target"))
                .action(act(
                    &mut resolve,
                    Ids::target(),
                    Action::Ritual(RitualCmd::EditTarget),
                    ActionKind::Primary,
                ));
            target = match &t.target {
                Some(tg) => target.value(TreeText::target(
                    crate::tools::recast::input::target_label(tg),
                )),
                None => target.value(TreeText::hexe("not set")),
            };
            place = place.child(target);
            // The template.
            let mut editor = NodeSpec::new(
                slot("editor"),
                Role::RequestView { editable: true },
                TreeText::hexe("Template"),
            )
            .context(ctx(Context::Editor))
            .value(crate::tools::traffic_view::summary(t.template.message()))
            .state(focusable(on(TEMPLATE) && !t.find.typing()));
            // The bottom bar (the message role's): find and replace, the
            // size.
            for c in crate::ui::roles::message::find::nodes(
                &t.find,
                &template_meta(t),
                Ids::template(),
                on(TEMPLATE),
                false,
                true,
                &mut resolve,
            ) {
                editor = editor.child(c);
            }
            place = place.child(region(TEMPLATE, "Template", template_title(t)).child(editor));
            place = place.child(points(t, &mut resolve, on(POINTS)));
        }
        RitualView::Payloads | RitualView::Options => {
            place = place.child(region(FORM, t.view.title(), form_title(t)).child(form(
                t,
                w.form,
                &mut resolve,
                on(FORM),
                editing,
            )));
        }
        RitualView::Results => {
            place = place.child(results(t, w, &mut resolve, on(TABLE)));
            let detail = render::response_detail(t, w.plain);
            for (pane, label, title) in [
                (REQUEST, "Request", "Request".to_owned()),
                (RESPONSE, "Response", detail),
            ] {
                let shown = if pane == REQUEST {
                    &t.request
                } else {
                    &t.response
                };
                let ed = shown.editor();
                let mut doc = NodeSpec::new(
                    slot("viewer"),
                    if pane == REQUEST {
                        Role::RequestView { editable: false }
                    } else {
                        Role::ResponseView
                    },
                    TreeText::hexe(label),
                )
                .context(ctx(Context::Editor))
                .state(focusable(on(pane)) | NodeState::READ_ONLY);
                doc = if ed.message().is_empty() {
                    doc.value(TreeText::hexe(empty_note(t)))
                } else {
                    // The shown message: the message role's node (its
                    // summary, the view switch, the exchange verbs).
                    crate::ui::roles::message::spec(
                        shown,
                        slot("viewer"),
                        label,
                        Ids::viewer(pane),
                        on(pane),
                        &t.exchange(),
                        &mut resolve,
                    )
                };
                // The Response title's detail holds target-derived words
                // (an error's first line): the region keeps it as a value.
                let mut reg = NodeSpec::new(
                    slot(pane_key(t.view, pane)),
                    Role::Region,
                    TreeText::hexe(label),
                )
                .state(NodeState::FOCUSABLE);
                if title != label {
                    reg = reg.value(TreeText::target(title));
                }
                place = place.child(reg.child(doc));
            }
        }
    }

    // The open text field, last so it holds the focus (`MODAL`).
    if editing {
        let (label, text) = if let Some(i) = &r.rename {
            ("Rename tab".to_owned(), i.text().to_owned())
        } else if let Some(i) = &r.target_edit {
            ("Target".to_owned(), i.text().to_owned())
        } else {
            let rows = t.rows();
            t.forms
                .iter()
                .find_map(|f| f.edit.as_ref())
                .map(|(field, input)| {
                    let label = rows
                        .iter()
                        .find(|row| row.field == *field)
                        .map_or_else(|| "Value".to_owned(), |row| row.label.trim().to_owned());
                    (label, input.text().to_owned())
                })
                .unwrap_or_default()
        };
        let mut state = NodeState::MODAL;
        if show_focus {
            state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
        }
        place = place.child(
            NodeSpec::new(slot("input"), Role::TextInput, TreeText::hexe(label))
                .value(TreeText::hexe(text))
                .context(ctx(Context::TextInput))
                .state(state),
        );
    }
    Built {
        spec: place,
        resolve,
    }
}

/// `FOCUSABLE`, and `FOCUSED` when `on`.
/// What the template's bottom bar says of it: its size as it stands.
pub(super) fn template_meta(t: &Tab) -> crate::ui::roles::message::find::Meta {
    crate::ui::roles::message::find::Meta {
        size: t.template.message().len(),
        time: None,
    }
}

fn focusable(on: bool) -> NodeState {
    if on {
        NodeState::FOCUSABLE | NodeState::FOCUSED
    } else {
        NodeState::FOCUSABLE
    }
}

/// Why a Results viewer is empty.
pub(super) fn empty_note(t: &Tab) -> String {
    match (&t.viewer_note, t.loading) {
        (_, Some(_)) => "Loading…".to_owned(),
        (Some(n), _) => crate::tools::proxy::columns::clean(n),
        (None, _) if t.results.selected_row().is_some() => String::new(),
        (None, _) => "Select a result".to_owned(),
    }
}

/// The Positions pane: the attack type and encode-all rows, the point
/// buttons, then one item per point.
fn points(t: &Tab, resolve: &mut Vec<(NodeId, ActionName, Action)>, on: bool) -> NodeSpec {
    let title = format!("Positions · {}", t.setup.attack_type.label());
    let mut region = NodeSpec::new(slot("positions"), Role::Region, TreeText::hexe("Positions"))
        .value(TreeText::hexe(title))
        .state(NodeState::FOCUSABLE);
    let mut list = NodeSpec::new(slot("list"), Role::List, TreeText::hexe("Position list"))
        .context(ctx(Context::List))
        .count(Count {
            total: (t.points.len() + FIRST_POINT) as u64,
            first_shown: 0,
        });
    let mut row_focused = false;
    let mut item = |row: usize, spec: NodeSpec| {
        let mut state = NodeState::EMPTY;
        if t.point_row == row {
            state |= NodeState::SELECTED;
            if on {
                state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                row_focused = true;
            }
        }
        spec.state(state)
    };
    // The attack type.
    let id = Ids::point_row(t, 0);
    let mut kind = NodeSpec::new(
        point_row_key(t, 0),
        Role::ListItem,
        TreeText::hexe("Attack"),
    )
    .value(TreeText::hexe(t.setup.attack_type.label()));
    for b in steps(resolve, id, RitualCmd::AttackStep) {
        kind = kind.child(b);
    }
    list = list.child(item(0, kind));
    // Every point's encoding at once.
    let state = super::encode_all(&t.points);
    let id = Ids::point_row(t, super::ROW_ENCODE);
    let mut all = NodeSpec::new(
        point_row_key(t, super::ROW_ENCODE),
        Role::ListItem,
        TreeText::hexe(render::ENCODE_ALL),
    )
    .value(TreeText::hexe(state.label()));
    if let Some(why) = state.fixed_why() {
        all = all.description(TreeText::hexe(why));
    } else {
        for b in steps(resolve, id, RitualCmd::EncodeAllStep) {
            all = all.child(b);
        }
    }
    list = list.child(item(super::ROW_ENCODE, all));
    // The points.
    const MAX_POINTS: usize = 1_000;
    for (k, p) in t.points.iter().enumerate().take(MAX_POINTS) {
        let row = k + FIRST_POINT;
        let (name, place, encoding) = point_parts(p);
        let id = Ids::point_row(t, row);
        let mut n = NodeSpec::new(
            point_row_key(t, row),
            Role::ListItem,
            TreeText::hexe(format!("Position {}", k + 1)),
        )
        .value(TreeText::target(name))
        .description(TreeText::hexe(match encoding {
            Some(e) => format!("{place} · {e}"),
            None => place,
        }));
        if encoding.is_some() {
            for b in steps(resolve, id, move |fwd| RitualCmd::EncodingStep(k, fwd)) {
                n = n.child(b);
            }
        }
        list = list.child(item(row, n));
    }
    let mut ls = NodeState::FOCUSABLE;
    if on && !row_focused {
        ls |= NodeState::FOCUSED;
    }
    let mut actions = NodeSpec::new(
        slot("actions"),
        Role::Toolbar,
        TreeText::hexe("Position actions"),
    );
    for (label, cmd) in [
        ("Add point", RitualCmd::AddPoint),
        ("Clear points", RitualCmd::ClearPoints),
        ("Auto points", RitualCmd::AutoPoints),
    ] {
        let mut b = button(
            resolve,
            point_button_key(cmd),
            Ids::point_button(cmd),
            label,
            cmd,
        );
        if cmd == RitualCmd::ClearPoints && t.points.is_empty() {
            b = b.state(NodeState::DISABLED);
        }
        actions = actions.child(b);
    }
    region = region.child(actions).child(list.state(ls));
    if let Some(e) = &t.pos_error {
        region = region.child(
            NodeSpec::new(slot("error"), Role::Alert, TreeText::hexe("Problem"))
                .value(TreeText::hexe(crate::tools::proxy::columns::clean(e))),
        );
    }
    region
}

/// The shown form (Payloads or Options): one item per row of `window`,
/// headings and notes as text, a stepped value's `‹` / `›` as buttons.
fn form(
    t: &Tab,
    window: (usize, usize),
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    on: bool,
    editing: bool,
) -> NodeSpec {
    let rows = t.rows();
    let fi = usize::from(t.view == RitualView::Options);
    let label = if t.view == RitualView::Payloads {
        "Payload settings"
    } else {
        "Option list"
    };
    let mut list = NodeSpec::new(slot("list"), Role::List, TreeText::hexe(label)).count(Count {
        total: rows.len() as u64,
        first_shown: window.0 as u64,
    });
    // An open field takes the keys (`text_input`), so the list adds no
    // context then (the chain is the field's).
    if !editing {
        list = list.context(ctx(Context::List));
    }
    let Some(st) = t.forms.get(fi) else {
        return list;
    };
    let mut row_focused = false;
    for (k, row) in rows.iter().enumerate().skip(window.0).take(window.1) {
        let key = form_key(row.field, k);
        let n = if row.look == Look::Header {
            NodeSpec::new(key, Role::Heading, TreeText::hexe(row.label.clone()))
        } else if row.field == Field::Note {
            NodeSpec::new(key, Role::Paragraph, TreeText::hexe("Note"))
                .value(TreeText::hexe(row.value.clone()))
        } else {
            let id = Ids::form_row(t.view, row.field, k);
            // A row with no label (`+ Add item`) is named by its value.
            let label = row.label.trim();
            let mut n = if label.is_empty() {
                NodeSpec::new(key, Role::ListItem, TreeText::hexe(row.value.clone()))
            } else {
                NodeSpec::new(key, Role::ListItem, TreeText::hexe(label.to_owned()))
                    .value(TreeText::hexe(row.value.clone()))
            };
            if row.value.contains('‹') && row.value.contains('›') {
                for b in steps(resolve, id, move |fwd| RitualCmd::FormStep(k, fwd)) {
                    n = n.child(b);
                }
            }
            let mut state = NodeState::EMPTY;
            if st.selected == k {
                state |= NodeState::SELECTED;
                if on {
                    state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                    row_focused = true;
                }
            }
            n.state(state)
        };
        list = list.child(n);
    }
    let mut ls = NodeState::FOCUSABLE;
    if on && !row_focused {
        ls |= NodeState::FOCUSED;
    }
    list.state(ls)
}

/// The Results pane (`results` context): the progress line and the filter
/// chips, then the table of `w.results` rows.
fn results(
    t: &Tab,
    w: &Windows,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    on: bool,
) -> NodeSpec {
    let res = &t.results;
    let mut region = NodeSpec::new(slot("results"), Role::Region, TreeText::hexe("Results"))
        .context(ctx(Context::Results))
        .state(NodeState::FOCUSABLE);
    let title = results_title(t);
    if title != "Results" {
        region = region.value(TreeText::hexe(title));
    }
    let progress = render::progress(t);
    region = region.child(
        NodeSpec::new(slot("progress"), Role::Status, TreeText::hexe("Progress"))
            .value(TreeText::hexe(progress.text.trim().to_owned())),
    );
    let mut filters = NodeSpec::new(slot("filters"), Role::Toolbar, TreeText::hexe("Filters"));
    for (f, label) in render::chips(t) {
        let (cmd, on) = match f {
            Some(f) => (RitualCmd::Filter(f), res.is_on(f)),
            None => (RitualCmd::FilterClear, false),
        };
        let mut b = NodeSpec::new(chip_key(f), Role::Button, TreeText::hexe(label)).action(act(
            resolve,
            Ids::chip(f),
            Action::Ritual(cmd),
            ActionKind::Primary,
        ));
        if f.is_some() {
            b = b.value(TreeText::hexe(if on { "on" } else { "off" }));
        }
        filters = filters.child(b);
    }
    region = region.child(filters);

    // The table: every column (the frame hides those it sheds).
    let all = render::columns(t, u16::MAX);
    let (sorted, dir) = res.sort();
    let greps = render::grep_headers(t);
    let mut header = NodeSpec::new(
        crate::ui::roles::table::header_key(),
        Role::Row,
        TreeText::hexe("Columns"),
    );
    for (c, _) in &all {
        let label = match c {
            Col::Grep(g) => greps.get(*g).cloned().unwrap_or_default(),
            other => other.sort().header().to_owned(),
        };
        let mut h =
            NodeSpec::new(col_key(*c), Role::ColumnHeader, TreeText::hexe(label)).action(act(
                resolve,
                Ids::heading(*c),
                Action::Ritual(RitualCmd::SortBy(c.sort())),
                ActionKind::Primary,
            ));
        if c.sort() == sorted && !matches!(c, Col::Grep(g) if *g > 0) {
            h = h.value(TreeText::hexe(match dir {
                super::results::SortDir::Asc => "ascending",
                super::results::SortDir::Desc => "descending",
            }));
        }
        if w.columns.as_ref().is_some_and(|shown| !shown.contains(c)) {
            h = h.state(NodeState::HIDDEN);
        }
        header = header.child(h);
    }
    let mut table = NodeSpec::new(slot("table"), Role::Table, TreeText::hexe("Result list"))
        .context(ctx(Context::List))
        .count(Count {
            total: res.shown() as u64,
            first_shown: w.results.0 as u64,
        })
        .child(header);
    let mut row_focused = false;
    for pos in w.results.0..w.results.0.saturating_add(w.results.1) {
        let Some(row) = res.row(pos) else {
            break;
        };
        let label = if row.baseline {
            "Base request".to_owned()
        } else {
            format!("Request {}", row.index.saturating_add(1))
        };
        let mut n = NodeSpec::new(result_key(row), Role::Row, TreeText::hexe(label));
        for (c, _) in &all {
            let text = render::cell_text(t, row, pos, *c, TREE_CELLS, w.plain);
            let target = matches!(c, Col::Extract);
            let mut cell = NodeSpec::new(
                col_key(*c),
                Role::Cell,
                TreeText::hexe(match c {
                    Col::Grep(g) => greps.get(*g).cloned().unwrap_or_default(),
                    other => other.sort().header().to_owned(),
                }),
            )
            .value(if target {
                TreeText::target(text)
            } else {
                TreeText::hexe(text)
            });
            if *c == Col::Interactions && !res.hits_at(pos).is_empty() {
                cell = cell.action(act(
                    resolve,
                    Ids::interactions(row),
                    Action::Ritual(RitualCmd::ShowInteractionsAt(pos)),
                    ActionKind::Primary,
                ));
            }
            n = n.child(cell);
        }
        let mut state = NodeState::EMPTY;
        if res.selected() == Some(pos) {
            state |= NodeState::SELECTED;
            if on {
                state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                row_focused = true;
            }
        }
        if res.mark_at(pos).is_some() {
            n = n.description(TreeText::hexe("marked"));
        }
        table = table.child(n.state(state));
    }
    let mut ts = NodeState::FOCUSABLE;
    if on && !row_focused {
        ts |= NodeState::FOCUSED;
    }
    region.child(table.state(ts))
}

/// The place subtree for the dispatcher ([`crate::tools::ToolView::tree`]):
/// the rows around each selection (a page), every results column, focus
/// as logic.
pub(super) fn lens_tree(r: &Ritual) -> crate::dispatch::LensTree {
    let page = r.page.max(1);
    let mut w = Windows::default();
    if let Some(t) = r.tab() {
        let fi = usize::from(t.view == RitualView::Options);
        if let Some(st) = t.forms.get(fi) {
            w.form = (st.offset, page);
        }
        w.results = (t.results.offset(), page);
    }
    let built = build(r, &w, true);
    crate::dispatch::LensTree {
        spec: built.spec,
        resolve: built.resolve,
    }
}

/// Ritual's tree in the snapshot format (the capture harness).
#[cfg(test)]
pub(crate) fn snapshot_of(state: &crate::app::AppState) -> Option<String> {
    let lens = state
        .tools
        .get(crate::tools::ToolId::Ritual.index())?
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
