//! The Settings tab's semantic tree (ST5, `docs/arch/semantic-tree.md`
//! §16 WP-T5, schema in `docs/ux/settings.md` "Tree schema"): a pure
//! function of the tab's state. Under the window root sits
//! `Place(settings)`; under it Sections (a `List` of the sections, built-in
//! and plugin), the Settings pane (the shown section's rows as a `List`
//! keyed by row, the value being typed as a `TextInput`, and the pane's
//! buttons as a `Controls` group), and the match-and-replace rule form
//! (`rules_form::tree`, `MODAL`) while it is open.
//!
//! **Buttons.** The Settings pane's buttons (a row's `Edit` / `Reset`, a
//! footer's actions, a path pick, a keymap context step, the list and
//! map editor's rows, a tip's box) are drawn inside text the frame lays
//! out, so the frame places each as the node keyed by its action
//! ([`crate::tools::lens_tree::control_key`]) and the tab keeps the ones
//! the last frame drew (`Settings::controls`): the next frame's and the
//! dispatcher's tree list them, so a button is a node from the frame
//! after it first appears.
//!
//! **Chain.** The focus path's contexts are the pane chain exactly
//! (pinned in the tests): Sections adds `list` then `settings_sections`;
//! the Settings pane `list` (or `text_input` while a value, a search or
//! a find is typed) then `settings_fields`; the rule form `settings`
//! (and `text_input` on a typed field); the place `settings`.
//!
//! **Origins (§12).** Section and setting names are HEXE's; a value, an
//! unknown key, a wordlist or extension name and a note are the user's
//! file's (`Origin::Target`); a plugin section's text is the plugin's.
//! Nothing here is offered to agents: every action changes a setting.

use std::borrow::Cow;

use hexe_core::tree::{
    ActionKind, ActionName, ContextName, Count, NodeAction, NodeId, NodeKey, NodeSpec, NodeState,
    Role, TreeText,
};
use ratatui::layout::Rect;

use super::model::Row;
use super::plugin::SectionRow;
use super::{Settings, FIELDS, SECTIONS};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget};
use crate::keymap::Context;
use crate::tools::lens_tree::Nodes;
use crate::tools::ToolView;

/// Longest text kept as a node value.
const VALUE_CHARS: usize = 120;

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

fn ordinal(i: usize) -> NodeKey {
    NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX))
}

fn ctx(c: Context) -> ContextName {
    ContextName::new(c.name())
}

/// `text` on one line and cut, as the user's file's text.
fn untrusted(text: &str) -> TreeText {
    TreeText::target(
        text.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(VALUE_CHARS)
            .collect::<String>(),
    )
}

/// A button's key from the action it runs: the action's id and a hash
/// of the whole action, so two buttons of one id (a pick on two rows)
/// are two nodes, and a frame and the dispatcher agree on the node
/// without knowing where the button is drawn.
pub(crate) fn control_key(action: &Action) -> NodeKey {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in format!("{action:?}").bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    NodeKey::Slot(Cow::Owned(format!("{}~{h:016x}", action.id())))
}

/// The buttons a frame placed as Settings controls (in the layout under
/// [`Ids::controls`] or a row), with the line each is on, in drawing
/// order and once each.
pub(crate) fn controls_in(hits: &HitMap) -> Vec<(u16, Action)> {
    let mut out: Vec<(u16, Action)> = Vec::new();
    let rows: Vec<(u16, usize)> = hits
        .lowered()
        .filter_map(|(r, t)| match t {
            HitTarget::Row { pane, row, .. } if *pane == FIELDS => {
                Some((r.y, usize::try_from(*row).ok()?))
            }
            _ => None,
        })
        .collect();
    for (rect, id, _) in hits.layout() {
        let Some((_, press)) = hits.lowered().find(|(r, _)| r == rect) else {
            continue;
        };
        let action = match press {
            HitTarget::Button(a) | HitTarget::ReleaseButton(a) => (**a).clone(),
            _ => continue,
        };
        let key = control_key(&action);
        let ours = *id == Ids::controls().child(&key)
            || rows
                .iter()
                .any(|(y, i)| *y == rect.y && *id == Ids::row(*i).child(&key));
        if ours && !out.iter().any(|(_, a)| *a == action) {
            out.push((rect.y, action));
        }
    }
    out
}

/// The ids the renderer places nodes by.
pub(crate) struct Ids;

impl Ids {
    /// `Place(settings)`.
    pub fn place() -> NodeId {
        NodeId::root(&crate::dispatch::root_key()).child(&slot("settings"))
    }

    /// Pane `pane`.
    pub fn pane(pane: usize) -> NodeId {
        Self::place().child(&slot(if pane == SECTIONS {
            "sections"
        } else {
            "fields"
        }))
    }

    /// Row `n` of the Sections list.
    pub fn section(n: usize) -> NodeId {
        Self::pane(SECTIONS).child(&slot("list")).child(&ordinal(n))
    }

    /// Row `i` of the shown section.
    pub fn row(i: usize) -> NodeId {
        Self::pane(FIELDS).child(&slot("list")).child(&ordinal(i))
    }

    /// The Settings pane's buttons that are on no row (footer, banners).
    pub fn controls() -> NodeId {
        Self::pane(FIELDS).child(&slot("controls"))
    }
}

/// What a row is called (HEXE's words) and what it holds.
fn row_text(t: &Settings, row: &Row) -> (String, Option<TreeText>) {
    match row {
        Row::Heading(h) => ((*h).to_owned(), None),
        Row::Setting(s) => (s.label.to_owned(), None),
        Row::Entry { label, value, .. } => (label.clone(), Some(untrusted(value))),
        Row::Unknown(_) => ("Unknown key".to_owned(), None),
        Row::Wordlist(name) => ("Wordlist".to_owned(), Some(untrusted(name))),
        Row::ApiKey => ("API key".to_owned(), None),
        Row::UpstreamRule(i) => {
            let rules = t.rule_views();
            (
                "Rule".to_owned(),
                rules.get(*i).map(|r| untrusted(&r.shown)),
            )
        }
        Row::UpstreamPassword(i) => {
            // `set` or why not; the password itself is nowhere here.
            let v = t.upstream_password(*i);
            (
                "Proxy password".to_owned(),
                v.map(|(who, value, _)| untrusted(&format!("{who} · {value}"))),
            )
        }
        Row::Note { text, .. } => ("Note".to_owned(), Some(untrusted(text))),
        Row::Button(_, text) => ((*text).to_owned(), None),
        Row::Problem(_) => ("Problem".to_owned(), None),
        Row::Blank => ("Blank".to_owned(), None),
        Row::KeyContext => ("Context".to_owned(), None),
        Row::KeySearch => ("Search".to_owned(), None),
        Row::Binding(_) => ("Binding".to_owned(), None),
        Row::Plugin(_) => {
            let v = t
                .plugin_section()
                .map(|s| TreeText::plugin(s.plugin_id.clone(), s.title.clone()));
            ("Plugin setting".to_owned(), v)
        }
        Row::Tip(_) => ("Tip".to_owned(), None),
        Row::Rule(_) => ("Rule".to_owned(), None),
        Row::Extension(name) => ("Browser extension".to_owned(), Some(untrusted(name))),
    }
}

/// What a button is called: the choice, the step or the button row's
/// text where the model knows it, else the action's title.
fn button_label(rows: &[Row], action: &Action) -> String {
    use super::actions::SettingsCmd;
    let Action::Settings(cmd) = action else {
        return action.title().to_owned();
    };
    match cmd {
        SettingsCmd::Pick(row, c) => match rows.get(*row) {
            Some(Row::Setting(s)) => match s.kind {
                crate::config::schema::Kind::Enum(choices) => choices
                    .get(*c)
                    .map_or_else(|| action.title().to_owned(), |x| x.value.to_owned()),
                _ => action.title().to_owned(),
            },
            _ => action.title().to_owned(),
        },
        SettingsCmd::StepAt(_, up) => if *up { "Step up" } else { "Step down" }.to_owned(),
        SettingsCmd::Button(id) => rows
            .iter()
            .find_map(|r| match r {
                Row::Button(b, text) if b == id => Some((*text).to_owned()),
                _ => None,
            })
            .unwrap_or_else(|| action.title().to_owned()),
        _ => action.title().to_owned(),
    }
}

/// The button node for `action` under `parent`.
fn button(
    rows: &[Row],
    parent: NodeId,
    action: &Action,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let key = control_key(action);
    let name = action.id();
    resolve.push((parent.child(&key), ActionName::new(name), action.clone()));
    let label = button_label(rows, action);
    NodeSpec::new(key, Role::Button, TreeText::hexe(label)).action(NodeAction::new(
        name,
        action.title(),
        ActionKind::Primary,
    ))
}

/// One frame's (or the dispatcher's) tree.
pub(crate) struct Built {
    /// The window root with `Place(settings)` its only child.
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it resolves to.
    pub resolve: Vec<(NodeId, ActionName, Action)>,
}

impl Built {
    /// The frame's tree and table.
    pub(crate) fn nodes(self) -> Nodes {
        Nodes::new(self.spec, self.resolve)
    }
}

/// The tab's tree. `show_focus`: mark the focused node `FOCUSED` (the
/// dispatcher always does).
pub(crate) fn build(t: &Settings, show_focus: bool) -> Built {
    let mut resolve = Vec::new();
    let form_open = t.rules.form.is_some();
    let focus = (show_focus && !form_open).then(|| t.panes.focus());
    let place_id = Ids::place();

    // Sections.
    let list = t.section_list();
    let mut sec_list = NodeSpec::new(slot("list"), Role::List, TreeText::hexe("Sections"))
        .context(ctx(Context::List))
        .count(Count {
            total: list.len() as u64,
            first_shown: 0,
        });
    let mut row_focused = false;
    for (n, entry) in list.iter().enumerate() {
        let (label, value, selected) = match entry {
            SectionRow::Builtin(s) => (
                "Section",
                TreeText::hexe(s.title()),
                *s == t.section && t.plugins.selected.is_none(),
            ),
            SectionRow::Plugin(key) => {
                let Some(sec) = t.plugins.registry.plugin(key) else {
                    continue;
                };
                (
                    "Plugin section",
                    TreeText::plugin(sec.plugin_id.clone(), sec.title.clone()),
                    t.plugins.selected.as_deref() == Some(key.as_str()),
                )
            }
            // Rules between groups are not rows.
            _ => continue,
        };
        let mut state = NodeState::FOCUSABLE;
        if selected {
            state |= NodeState::SELECTED;
            if focus == Some(SECTIONS) {
                state |= NodeState::FOCUSED;
                row_focused = true;
            }
        }
        sec_list = sec_list.child(
            NodeSpec::new(ordinal(n), Role::ListItem, TreeText::hexe(label))
                .value(value)
                .state(state),
        );
    }
    if focus == Some(SECTIONS) && !row_focused {
        sec_list = sec_list.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
    } else {
        sec_list = sec_list.state(NodeState::FOCUSABLE);
    }
    let sections = NodeSpec::new(slot("sections"), Role::Region, TreeText::hexe("Sections"))
        .context(ctx(Context::SettingsSections))
        .child(sec_list);

    // The Settings pane.
    let typing = t.pane_chain(FIELDS).first() == Some(&Context::TextInput);
    let rows = t.rows(t.section);
    let (first, last) = t.shown_rows;
    let mut fields_list = NodeSpec::new(slot("list"), Role::List, TreeText::hexe("Settings"))
        .context(ctx(Context::List))
        .count(Count {
            total: rows.len() as u64,
            first_shown: first.min(rows.len()) as u64,
        });
    let mut row_focused = false;
    for (i, row) in rows
        .iter()
        .enumerate()
        .skip(first)
        .take(last.saturating_sub(first).max(1))
    {
        let (label, value) = row_text(t, row);
        let role = if row.selectable() {
            Role::ListItem
        } else {
            Role::Label
        };
        let mut node = NodeSpec::new(ordinal(i), role, TreeText::hexe(label));
        if let Some(v) = value {
            node = node.value(v);
        }
        // The row's own buttons (a chip, a step, a toggle, a pick).
        let rid = Ids::row(i);
        for a in t
            .controls
            .iter()
            .filter(|(r, _)| *r == Some(i))
            .map(|(_, a)| a)
        {
            node = node.child(button(&rows, rid, a, &mut resolve));
        }
        if row.selectable() {
            let mut state = NodeState::FOCUSABLE;
            if i == t.row {
                state |= NodeState::SELECTED;
                if focus == Some(FIELDS) && !typing {
                    state |= NodeState::FOCUSED;
                    row_focused = true;
                }
            }
            node = node.state(state);
        }
        fields_list = fields_list.child(node);
    }
    let mut state = NodeState::FOCUSABLE;
    if focus == Some(FIELDS) && !typing && !row_focused {
        state |= NodeState::FOCUSED;
    }
    fields_list = fields_list.state(state);
    let title = super::render::fields_title(t);
    let mut fields = NodeSpec::new(slot("fields"), Role::Region, TreeText::hexe("Settings"))
        .context(ctx(Context::SettingsFields))
        .child(fields_list);
    if !title.is_empty() {
        fields = fields.value(TreeText::hexe(title));
    }
    if typing {
        // Rule 12: a wordlist's path is a `Field(Path)` (it completes on
        // Tab because of its role); any other value is a text input.
        let path = t.completes_path();
        let (role, label) = if path {
            (crate::ui::roles::field::PATH, "Path")
        } else {
            (Role::TextInput, "Value")
        };
        let mut input = NodeSpec::new(slot("input"), role, TreeText::hexe(label))
            .context(ctx(Context::TextInput))
            .state(NodeState::FOCUSABLE);
        if focus == Some(FIELDS) {
            input = input.state(NodeState::FOCUSED);
        }
        if path {
            input = crate::ui::roles::field::with_note(input, t.path_candidates());
            input = crate::ui::roles::field::with_complete(
                input,
                Ids::pane(FIELDS).child(&slot("input")),
                &mut resolve,
            );
        }
        fields = fields.child(input);
    }
    let shown = |i: usize| i >= first && i < last.max(first + 1);
    let loose: Vec<&Action> = t
        .controls
        .iter()
        .filter(|(r, _)| !r.is_some_and(shown))
        .map(|(_, a)| a)
        .collect();
    if !loose.is_empty() {
        let gid = Ids::controls();
        let mut group = NodeSpec::new(slot("controls"), Role::Group, TreeText::hexe("Controls"));
        for a in loose {
            group = group.child(button(&rows, gid, a, &mut resolve));
        }
        fields = fields.child(group);
    }

    let mut place = NodeSpec::new(
        slot("settings"),
        Role::Place(Cow::Borrowed("settings")),
        TreeText::hexe("Settings"),
    )
    .context(ctx(Context::Settings))
    .child(sections)
    .child(fields);
    if let Some(f) = &t.rules.form {
        place = place.child(super::rules_form::tree(f, place_id, &mut resolve));
    }
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(place);
    Built {
        spec: root,
        resolve,
    }
}

/// The place subtree for the dispatcher ([`crate::tools::ToolView::tree`]).
pub(crate) fn lens_tree(t: &Settings) -> crate::dispatch::LensTree {
    let built = build(t, true);
    crate::dispatch::LensTree::from_window(built.spec, built.resolve)
}

/// The hit map with the frame's tree: a pane or row is placed as its
/// node with the press it always had, a button as the node keyed by its
/// action ([`Hits::control`]); the rest reaches the map through `Deref`.
pub(crate) struct Hits<'a> {
    /// The frame's hit map.
    pub map: &'a mut HitMap,
    /// The frame's tree.
    pub nodes: &'a Nodes,
    /// The Settings rows placed so far and the line each is on: a button
    /// on a row's line is that row's.
    pub rows: Vec<(u16, usize)>,
}

impl Hits<'_> {
    /// Node `id` at `rect` with `press`.
    pub(crate) fn node(&mut self, rect: Rect, id: NodeId, press: HitTarget) {
        if let HitTarget::Row { pane, row, .. } = &press {
            if *pane == FIELDS {
                self.rows
                    .push((rect.y, usize::try_from(*row).unwrap_or(usize::MAX)));
            }
        }
        self.nodes.place_as(self.map, rect, id, press);
    }

    /// The button `press` at `rect`: its node under `controls` (bare
    /// until the tree holds it, the frame after it first appears).
    pub(crate) fn control(&mut self, rect: Rect, press: HitTarget) {
        let row = self.rows.iter().rev().find(|(y, _)| *y == rect.y).copied();
        let id = match &press {
            HitTarget::Button(a) | HitTarget::ReleaseButton(a) => {
                let key = control_key(a);
                match row {
                    Some((_, i)) if self.nodes.get(Ids::row(i).child(&key)).is_some() => {
                        Ids::row(i).child(&key)
                    }
                    _ => Ids::controls().child(&key),
                }
            }
            _ => {
                self.map.push(rect, press);
                return;
            }
        };
        if self.nodes.get(id).is_none() {
            // Not in this frame's tree yet: the bare press, and a layout
            // entry so the tab finds it for the next tree.
            self.map.place(rect, id, crate::ui::roles::Part::Body);
        }
        self.nodes.place_as(self.map, rect, id, press);
    }
}

impl std::ops::Deref for Hits<'_> {
    type Target = HitMap;
    fn deref(&self) -> &HitMap {
        self.map
    }
}

impl std::ops::DerefMut for Hits<'_> {
    fn deref_mut(&mut self) -> &mut HitMap {
        self.map
    }
}

/// The tab's tree in the snapshot format (the capture harness).
#[cfg(test)]
pub(crate) fn snapshot_of(state: &crate::app::AppState) -> Option<String> {
    let lens = state
        .tools
        .get(crate::tools::ToolId::Settings.index())?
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
