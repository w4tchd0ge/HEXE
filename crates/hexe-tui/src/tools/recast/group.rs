//! Recast **groups** in the UI (Q3, `docs/ux/recast.md` §B): the group
//! chip and its mode menu, `[ Cast group ]` with the all-or-nothing scope
//! confirm, the `[ Group… ]` dialog (add to a group, make one, remove,
//! reorder, rename, captures), Mark rows over the bench, and the change
//! marks from a tab's original bytes.
//!
//! The model is core ([`RecastSet`]'s groups); the dialog edits a working
//! copy and applies it on `[ Done ]`, so `[ Cancel ]` discards. Nothing is
//! ever sent by the dialog, the chip or Mark rows (rule 9); only
//! [`GroupCmd::Cast`] casts, through
//! [`RecastEngine::send_group`](hexe_core::recast::RecastEngine::send_group).

use std::collections::BTreeSet;
use std::sync::Arc;

use hexe_core::http::HttpMessage;
use hexe_core::net::Target;
use hexe_core::recast::{
    capture_problem, CaptureDef, CaptureWhere, GroupCastError, GroupId, GroupMember, GroupMode,
    RecastGroup, RecastSet, RecastTab, TabId,
};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use super::input::{InputOutcome, LineInput};
use super::{display_text, Asked, Recast, TOAST_CELLS};
use crate::action::{Action, DialogButton, DialogPress, GroupCmd};
use crate::dialog::Dialog;
use crate::hit::{HitMap, HitTarget};
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::menu::{Entry, Item};
use crate::theme::Theme;
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, Handled, ToolCx, ToolId};
use crate::ui::{ellipsize, width};

/// Widest the dialog gets (`recast.md` §B.4).
const DIALOG_MAX: u16 = 66;

/// A member's scope state in the dialog (computed when it opens).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowStatus {
    /// Its target is in scope.
    InScope,
    /// Its target is out of scope.
    OutOfScope,
    /// It has no target.
    NoTarget,
}

/// State 1: the shown (or marked) items are added to a group.
#[derive(Debug, Clone)]
pub(crate) struct AddDialog {
    /// The items to add, in bench order.
    pub(crate) tabs: Vec<TabId>,
    /// What the head names (`/search`, or `3 items`).
    pub(crate) what: String,
    /// The groups to choose from.
    pub(crate) groups: Vec<(GroupId, String)>,
    /// Index into `groups`; `groups.len()` is `New group…`.
    pub(crate) choice: usize,
    /// The new group's name.
    pub(crate) name: LineInput,
    /// The new group's mode.
    pub(crate) mode: GroupMode,
    /// How many of `tabs` are in another group (they move).
    pub(crate) moving: usize,
    /// The focused field.
    pub(crate) focus: AddField,
    /// Why `[ Add ]` did nothing.
    pub(crate) error: Option<String>,
}

/// State 1's fields, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AddField {
    /// `Add … to` (the group choice).
    Choice,
    /// The new group's Name (only with `New group…`).
    Name,
    /// The new group's Mode (only with `New group…`).
    Mode,
    /// `[ Add ]`.
    Add,
    /// `[ Cancel ]`.
    Cancel,
}

/// State 2: the shown item's group, edited.
#[derive(Debug, Clone)]
pub(crate) struct EditDialog {
    /// The group.
    pub(crate) group: GroupId,
    /// The item the dialog was opened from.
    pub(crate) shown: TabId,
    /// Name.
    pub(crate) name: LineInput,
    /// Mode.
    pub(crate) mode: GroupMode,
    /// Cookies shared.
    pub(crate) cookies: bool,
    /// The members (working copy), with their titles and scope state.
    pub(crate) members: Vec<(GroupMember, String, RowStatus)>,
    /// The selected member row.
    pub(crate) selected: usize,
    /// The focused field.
    pub(crate) focus: EditField,
    /// The capture form, while open.
    pub(crate) capture: Option<CaptureForm>,
    /// A message under the buttons (mixed hosts, a limit).
    pub(crate) note: Option<String>,
}

/// State 2's fields, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditField {
    /// Name.
    Name,
    /// Mode.
    Mode,
    /// Cookies shared.
    Cookies,
    /// The items list.
    Items,
    /// The selected item's own cookie switch (`use_cookie_jar`).
    ItemCookies,
    /// `[ + Capture ]`.
    AddCapture,
    /// `[ Done ]`.
    Done,
    /// `[ Remove this item ]`.
    Remove,
    /// `[ Delete group ]`.
    Delete,
    /// `[ Cancel ]`.
    Cancel,
}

/// Tab order; the buttons in their row's order: `[ Done ]` `[ Cancel ]`,
/// then, apart, `[ Remove this item ]` `[ Delete group ]` (so Delete is
/// never next to the default).
const EDIT_FIELDS: [EditField; 10] = [
    EditField::Name,
    EditField::Mode,
    EditField::Cookies,
    EditField::Items,
    EditField::ItemCookies,
    EditField::AddCapture,
    EditField::Done,
    EditField::Cancel,
    EditField::Remove,
    EditField::Delete,
];

/// The `[ + Capture ]` form (Name, Where, Expression).
#[derive(Debug, Clone)]
pub(crate) struct CaptureForm {
    /// Name.
    pub(crate) name: LineInput,
    /// Where.
    pub(crate) from: CaptureWhere,
    /// Expression.
    pub(crate) expr: LineInput,
    /// The focused field: 0 name, 1 where, 2 expression, 3 add, 4 cancel.
    pub(crate) focus: usize,
    /// The error under the form (`regex does not compile: … at 4`).
    pub(crate) error: Option<String>,
}

/// The `[ Group… ]` dialog.
#[derive(Debug, Clone)]
pub(crate) enum GroupDialog {
    /// Not in a group (or several marked items): add to one.
    Add(AddDialog),
    /// In a group: edit it.
    Edit(EditDialog),
}

impl GroupDialog {
    /// True while a text field has focus (the chain gets `TextInput`).
    pub(crate) fn typing(&self) -> bool {
        match self {
            Self::Add(a) => a.focus == AddField::Name,
            Self::Edit(e) => match &e.capture {
                Some(c) => c.focus == 0 || c.focus == 2,
                None => e.focus == EditField::Name,
            },
        }
    }
}

fn next_mode(m: GroupMode) -> GroupMode {
    let all = GroupMode::ALL;
    let i = all.iter().position(|x| *x == m).unwrap_or(0);
    all.get((i + 1) % all.len()).copied().unwrap_or_default()
}

fn next_where(w: CaptureWhere) -> CaptureWhere {
    let all = CaptureWhere::ALL;
    let i = all.iter().position(|x| *x == w).unwrap_or(0);
    all.get((i + 1) % all.len()).copied().unwrap_or_default()
}

/// The chip's text and tone (`recast.md` §B.3/§B.7), or `None` when the
/// item is in no group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chip {
    /// The group's name (cut to 24 cells).
    pub(crate) name: String,
    /// `3 of 3`.
    pub(crate) position: String,
    /// The mode's words, or a state (`casting 2 of 3 ↻`, a problem).
    pub(crate) state: String,
    /// How the state is drawn.
    pub(crate) tone: ChipTone,
}

/// How the chip's state reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChipTone {
    /// The mode (`text`).
    Normal,
    /// A cast is running (`accent`).
    Casting,
    /// The mode cannot run the members (`danger`).
    Danger,
    /// Something to fix first (`warn`).
    Warn,
}

impl Chip {
    /// The chip's full label (`group login flow · 3 of 3 · sequence, one
    /// connection ▾`) and its shorter forms, longest first: without the
    /// state, without the position, with the name cut to `group …`.
    pub(crate) fn labels(&self) -> [String; 4] {
        [
            format!("group {} · {} · {} ▾", self.name, self.position, self.state),
            format!("group {} · {} ▾", self.name, self.position),
            format!("group {} ▾", self.name),
            "group … ▾".to_owned(),
        ]
    }
}

/// The member of `members` (in this order, under `mode`) that reads a
/// `{{name}}` it cannot get, and why: the engine's own check
/// ([`capture_problem`], QA-1920), on the bytes a cast would render
/// ([`RecastTab::cast_template`]), so the UI says it before the cast.
pub(crate) fn members_problem(
    set: &RecastSet,
    mode: GroupMode,
    members: &[GroupMember],
    current: TabId,
) -> Option<(TabId, String)> {
    let p = capture_problem(mode, members, current, |tab| {
        set.tab(tab).map(|t| t.cast_template().as_bytes())
    })?;
    let title = set
        .tab(p.tab)
        .map(|t| display_text(&super::shown_title(t), 20))
        .unwrap_or_default();
    Some((p.tab, format!("✗ {}", p.error(title))))
}

/// Why `group`'s mode cannot run its members, if it cannot (`current`: the
/// shown member).
pub(crate) fn mode_problem(set: &RecastSet, group: &RecastGroup, current: TabId) -> Option<String> {
    members_problem(set, group.mode(), group.members(), current).map(|(_, why)| why)
}

/// The chip for the shown tab.
pub(crate) fn chip(set: &RecastSet, tab: &RecastTab) -> Option<Chip> {
    let g = set.group_of(tab.id())?;
    let n = g.members().len();
    let at = g.position(tab.id()).map_or(0, |i| i + 1);
    let members: Vec<&RecastTab> = g.members().iter().filter_map(|m| set.tab(m.tab)).collect();
    let sending = members.iter().filter(|t| t.is_sending()).count();
    let no_target = members.iter().filter(|t| t.target().is_none()).count();
    let (state, tone) = if sending > 0 {
        let k = (n - sending + 1).min(n);
        (format!("casting {k} of {n} ↻"), ChipTone::Casting)
    } else if let Some(p) = mode_problem(set, g, tab.id()) {
        (p, ChipTone::Danger)
    } else if no_target > 0 {
        let s = if no_target == 1 { " has" } else { "s have" };
        (format!("{no_target} item{s} no target"), ChipTone::Warn)
    } else {
        (g.mode().label().to_owned(), ChipTone::Normal)
    };
    Some(Chip {
        name: display_text(g.name(), 24),
        position: format!("{at} of {n}"),
        state,
        tone,
    })
}

/// True when the members of `g` go to more than one target.
fn mixed_targets(set: &RecastSet, g: &RecastGroup) -> bool {
    let mut targets = g
        .members()
        .iter()
        .filter_map(|m| set.tab(m.tab).and_then(RecastTab::target));
    match targets.next() {
        Some(first) => targets.any(|t| t != first),
        None => false,
    }
}

/// The chip's menu (`recast.md` §B.3): the four modes (the current one
/// ticked), notes on what the mode does here, Rename group…, Group….
pub(crate) fn mode_menu(set: &RecastSet, g: &RecastGroup) -> Vec<Entry> {
    let mut out = Vec::new();
    for m in GroupMode::ALL {
        out.push(
            Item::new(Action::RecastGroup(GroupCmd::Mode(m)))
                .label(m.label())
                .checked(m == g.mode())
                .into(),
        );
        // The truth beside the user's name for the race (never "one TCP
        // packet" or HTTP/2, design note §8).
        if let Some(note) = m.note() {
            // Two rows, so a menu's width never cuts it.
            for part in note.split(" · ") {
                out.push(Entry::Header(format!("  {part}")));
            }
        }
    }
    if mixed_targets(set, g) {
        out.push(Entry::Header(
            "  one connection per host: a new one where the host changes".to_owned(),
        ));
    }
    let follows = g.members().iter().any(|m| {
        set.tab(m.tab).is_some_and(|t| {
            t.options().follow_redirects != hexe_core::recast::RedirectPolicy::Never
        })
    });
    if follows {
        out.push(Entry::Header(
            "  redirects are not followed in a group".to_owned(),
        ));
    }
    out.push(Entry::Separator);
    out.push(
        Item::new(Action::RecastGroup(GroupCmd::Rename))
            .label("Rename group…")
            .into(),
    );
    out.push(
        Item::new(Action::RecastGroup(GroupCmd::Dialog))
            .label("Group…")
            .into(),
    );
    out
}

/// The bench's right-click menu on a group (heading or member; the item is
/// already shown): the group's verbs, then the item's.
pub(crate) fn bench_menu(set: &RecastSet, g: &RecastGroup, collapsed: bool) -> Vec<Entry> {
    let group = |c: GroupCmd, label: &str| -> Entry {
        Item::new(Action::RecastGroup(c)).label(label).into()
    };
    let mut out = vec![
        Entry::Header(format!("group {}", display_text(g.name(), 24))),
        group(GroupCmd::Cast, "Cast group"),
        group(GroupCmd::Rename, "Rename group…"),
        group(GroupCmd::ModeMenu, "Change mode…"),
        group(
            GroupCmd::Collapse,
            if collapsed { "Expand" } else { "Collapse" },
        ),
        group(GroupCmd::Dialog, "Group…"),
        group(GroupCmd::Delete, "Delete group…"),
        Entry::Separator,
    ];
    let title = set
        .active()
        .map(|t| display_text(&super::shown_title(t), 24))
        .unwrap_or_default();
    out.push(Entry::Header(format!("item {title}")));
    out.push(group(GroupCmd::RemoveItem, "Remove from group"));
    // Playtest #7 audit (QA-2321): `Ungroup all…` ran `Delete group…`
    // again under a second name; the command is listed once, above.
    out
}

/// The bench as drawn (`recast.md` §B.5): [`bench_order`] with each
/// collapsed group reduced to its heading (`▶ (3) name`) over one row — the
/// shown member when it is one of them, else the first. Headings carry
/// their glyph: `▼ name` expanded.
pub(crate) fn bench_shown(
    set: &RecastSet,
    collapsed: &BTreeSet<GroupId>,
) -> Vec<(usize, Option<String>, bool)> {
    let active = set.active_id();
    let mut out = Vec::with_capacity(set.len());
    let mut done: BTreeSet<GroupId> = BTreeSet::new();
    for tab in set.tabs() {
        match set.group_of(tab.id()) {
            None => {
                if let Some(i) = set.position(tab.id()) {
                    out.push((i, None, false));
                }
            }
            Some(g) if done.insert(g.id()) => {
                let members: Vec<usize> = g
                    .members()
                    .iter()
                    .filter_map(|m| set.position(m.tab))
                    .collect();
                if collapsed.contains(&g.id()) {
                    let host = g
                        .members()
                        .iter()
                        .find(|m| Some(m.tab) == active)
                        .and_then(|m| set.position(m.tab))
                        .or(members.first().copied());
                    if let Some(i) = host {
                        let head = format!("▶ ({}) {}", members.len(), g.name());
                        out.push((i, Some(head), true));
                    }
                } else {
                    for (k, i) in members.into_iter().enumerate() {
                        let head = (k == 0).then(|| format!("▼ {}", g.name()));
                        out.push((i, head, true));
                    }
                }
            }
            Some(_) => {}
        }
    }
    out
}

/// The bench order (`recast.md` §B.5): ungrouped tabs in tab order; a
/// group at the place of its first member's tab, its members in order.
/// Each entry: the tab's display index and the heading before it (the
/// group's name, on the first member), and whether it is a member.
pub(crate) fn bench_order(set: &RecastSet) -> Vec<(usize, Option<String>, bool)> {
    let mut out = Vec::with_capacity(set.len());
    let mut done: BTreeSet<GroupId> = BTreeSet::new();
    for tab in set.tabs() {
        match set.group_of(tab.id()) {
            None => {
                if let Some(i) = set.position(tab.id()) {
                    out.push((i, None, false));
                }
            }
            Some(g) if done.insert(g.id()) => {
                for (k, m) in g.members().iter().enumerate() {
                    if let Some(i) = set.position(m.tab) {
                        let head = (k == 0).then(|| g.name().to_owned());
                        out.push((i, head, true));
                    }
                }
            }
            Some(_) => {}
        }
    }
    out
}

impl Recast {
    /// The scope status of `tab` for the dialog.
    fn row_status(&self, tab: &RecastTab, cx: &ToolCx) -> RowStatus {
        let Some(t) = tab.target() else {
            return RowStatus::NoTarget;
        };
        let scope = self.redirect_scope(cx);
        if scope
            .as_ref()
            .is_none_or(|s| s.request_in_scope_or_everything(t, tab.cast_template()))
        {
            RowStatus::InScope
        } else {
            RowStatus::OutOfScope
        }
    }

    /// Opens `[ Group… ]` for the shown item: state 2 when it is in a group,
    /// else state 1.
    pub(super) fn open_group_dialog(&mut self, focus_name: bool, cx: &mut ToolCx) {
        let Some(tab) = self.set.active() else {
            cx.toast_keys(super::NO_REQUEST, ToastLevel::Info);
            return;
        };
        let id = tab.id();
        match self.set.group_of(id).cloned() {
            Some(g) => {
                let members = g
                    .members()
                    .iter()
                    .filter_map(|m| {
                        let t = self.set.tab(m.tab)?;
                        Some((m.clone(), super::shown_title(t), self.row_status(t, cx)))
                    })
                    .collect();
                self.group_dialog = Some(GroupDialog::Edit(EditDialog {
                    group: g.id(),
                    shown: id,
                    name: LineInput::selected(g.name()),
                    mode: g.mode(),
                    cookies: g.shared_cookies(),
                    members,
                    selected: g.position(id).unwrap_or(0),
                    focus: if focus_name {
                        EditField::Name
                    } else {
                        EditField::Items
                    },
                    capture: None,
                    note: mixed_targets(&self.set, &g)
                        .then(|| "Items use different hosts · one connection per host".to_owned()),
                }));
            }
            None => self.open_add_dialog(vec![id]),
        }
    }

    /// State 1 for `tabs` (the shown item, or the marked bench items).
    fn open_add_dialog(&mut self, tabs: Vec<TabId>) {
        let groups: Vec<(GroupId, String)> = self
            .set
            .groups()
            .iter()
            .map(|g| (g.id(), g.name().to_owned()))
            .collect();
        let what = match tabs.as_slice() {
            [one] => self
                .set
                .tab(*one)
                .map_or_else(String::new, |t| display_text(&super::shown_title(t), 24)),
            many => format!("{} items", many.len()),
        };
        let moving = tabs
            .iter()
            .filter(|t| self.set.group_of(**t).is_some())
            .count();
        let new_name = format!("Group {}", self.set.groups().len() + 1);
        self.group_dialog = Some(GroupDialog::Add(AddDialog {
            tabs,
            what,
            choice: 0,
            name: LineInput::selected(&new_name),
            mode: GroupMode::default(),
            moving,
            focus: AddField::Choice,
            error: None,
            groups,
        }));
    }

    /// Mark rows' `Group N items…`: state 1 for the marked bench items.
    pub(super) fn group_marked(&mut self, cx: &mut ToolCx) {
        let order: Vec<TabId> = bench_order(&self.set)
            .into_iter()
            .filter_map(|(i, _, _)| self.set.tabs().get(i).map(RecastTab::id))
            .filter(|id| self.marks.contains(id))
            .collect();
        if order.is_empty() {
            cx.toast("Nothing marked", ToastLevel::Info);
            return;
        }
        self.marks.clear();
        self.open_add_dialog(order);
    }

    /// Every group command, and every action while the dialog is open (it
    /// traps them all but Quit and the palette). `None`: not ours.
    pub(super) fn group_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        if self.modal.is_some() || self.target_edit.is_some() {
            return None;
        }
        if self.group_dialog.is_some() {
            if matches!(action, Action::Quit | Action::CommandPalette) {
                return Some(Handled::No);
            }
            self.dialog_step(action, cx);
            return Some(Handled::Yes);
        }
        let Action::RecastGroup(cmd) = action else {
            return None;
        };
        match *cmd {
            GroupCmd::Cast => self.cast_group(None, cx),
            GroupCmd::Dialog => self.open_group_dialog(false, cx),
            GroupCmd::Rename => {
                if self.active_group().is_some() {
                    self.open_group_dialog(true, cx);
                } else {
                    cx.toast_keys(NOT_IN_GROUP, ToastLevel::Info);
                }
            }
            GroupCmd::ModeMenu => match self.active_group() {
                Some(g) => cx.request(AppRequest::OpenMenu(mode_menu(&self.set, &g))),
                None => cx.toast_keys(NOT_IN_GROUP, ToastLevel::Info),
            },
            GroupCmd::Mode(m) => match self.active_group() {
                Some(g) => {
                    self.set.set_group_mode(g.id(), m);
                    let note = m.note().map(|n| format!(" · {n}")).unwrap_or_default();
                    cx.toast(
                        display_text(&format!("{} · {}{note}", g.name(), m.label()), TOAST_CELLS),
                        ToastLevel::Info,
                    );
                }
                None => cx.toast_keys(NOT_IN_GROUP, ToastLevel::Info),
            },
            GroupCmd::Delete => match self.active_group() {
                Some(g) => self.ask_delete_group(&g, cx),
                None => cx.toast_keys(NOT_IN_GROUP, ToastLevel::Info),
            },
            GroupCmd::GroupMarked => self.group_marked(cx),
            GroupCmd::Collapse => match self.active_group() {
                Some(g) => self.toggle_collapse(g.id(), cx),
                None => cx.toast_keys(NOT_IN_GROUP, ToastLevel::Info),
            },
            GroupCmd::RemoveItem => self.remove_active_from_group(cx),
            // Dialog-only commands, and the swallowed second press of a
            // double click on a cast spot (QA-1843).
            GroupCmd::MemberUp
            | GroupCmd::MemberDown
            | GroupCmd::MemberRemove
            | GroupCmd::Press(_) => {}
        }
        Some(Handled::Yes)
    }

    /// Collapses or expands group `g` on the bench (`▼`/`▶`, this
    /// session): a collapsed group shows its heading with the count and one
    /// row, the shown member when it is one of them.
    fn toggle_collapse(&mut self, g: GroupId, cx: &mut ToolCx) {
        let name = self
            .set
            .group(g)
            .map(|g| g.name().to_owned())
            .unwrap_or_default();
        let collapsed = if self.group_ui.collapsed.remove(&g) {
            false
        } else {
            self.group_ui.collapsed.insert(g);
            true
        };
        let what = if collapsed { "Collapsed" } else { "Expanded" };
        // `{` in a name must not read as a key placeholder.
        let name = display_text(&name, 24).replace(['{', '}'], "");
        cx.toast_keys(
            format!("{what} {name} · {{recast.group_collapse}} toggles"),
            ToastLevel::Info,
        );
    }

    /// `Remove from group` (the bench menu, the palette): the shown item
    /// leaves its group and stays open; nothing is lost.
    fn remove_active_from_group(&mut self, cx: &mut ToolCx) {
        let Some(id) = self.set.active_id() else {
            cx.toast_keys(super::NO_REQUEST, ToastLevel::Info);
            return;
        };
        let Some(name) = self.set.group_of(id).map(|g| g.name().to_owned()) else {
            cx.toast_keys(NOT_IN_GROUP, ToastLevel::Info);
            return;
        };
        let title = self.set.tab(id).map(RecastTab::title).unwrap_or_default();
        self.set.remove_from_group(id);
        cx.toast(
            display_text(&format!("Removed {title} from {name}"), TOAST_CELLS),
            ToastLevel::Info,
        );
    }

    /// The Recast tab under a right press on the rail's bench (a row or a
    /// group heading), if it is one of Recast's: the bench lists Recast's
    /// items first (`BENCH_TOOLS`), so the bench index is the index into
    /// [`bench_shown`].
    pub(super) fn bench_tab_at(&self, at: &crate::action::MouseAt) -> Option<usize> {
        use crate::shell::quick_menu::ShellCmd;
        let Some(HitTarget::Button(a)) = &at.target else {
            return None;
        };
        let (Action::Shell(ShellCmd::Bench(n)) | Action::Shell(ShellCmd::BenchHeading(n))) = **a
        else {
            return None;
        };
        bench_shown(&self.set, &self.group_ui.collapsed)
            .get(n)
            .map(|(i, _, _)| *i)
    }

    /// The bench's right-click menu (mouse parity, `recast.md` §B.5) on the
    /// shown item's row or its group's heading: every row is the same
    /// [`Action`] as its key or dialog button. An item in no group offers
    /// `Add to group…`.
    pub(super) fn bench_menu_entries(&self) -> Vec<Entry> {
        match self.active_group() {
            Some(g) => bench_menu(&self.set, &g, self.group_ui.collapsed.contains(&g.id())),
            None => vec![Item::new(Action::RecastGroup(GroupCmd::Dialog))
                .label("Add to group…")
                .into()],
        }
    }

    /// The shown item's group, if any.
    pub(crate) fn active_group(&self) -> Option<RecastGroup> {
        let id = self.set.active_id()?;
        self.set.group_of(id).cloned()
    }

    fn ask_delete_group(&mut self, g: &RecastGroup, cx: &mut ToolCx) {
        let n = g.members().len();
        let s = if n == 1 { " stays" } else { "s stay" };
        let dialog = Dialog::destructive(
            ToolId::Recast,
            "Delete group?",
            vec![
                display_text(&format!("Delete group {}?", g.name()), 48),
                format!("{n} item{s} open."),
            ],
            ("deletes it", "keeps it"),
            "Delete group",
            Action::RecastGroup(GroupCmd::Delete),
        );
        self.asked.ask(&dialog, Asked::DeleteGroup(g.id()));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// The dialog's answer to "Delete group?".
    pub(super) fn delete_group(&mut self, id: GroupId, cx: &mut ToolCx) {
        if let Some(g) = self.set.delete_group(id) {
            self.group_dialog = None;
            cx.toast(
                display_text(&format!("Deleted group {}", g.name()), TOAST_CELLS),
                ToastLevel::Info,
            );
        }
    }

    // ---- casting -----------------------------------------------------------

    /// `[ Cast group ]` (`recast.md` §B.6): every member's target is
    /// scope-checked first; any out of scope asks `Cast group?` with
    /// `[ Cancel ]` the default. `confirmed` carries what the user accepted:
    /// per member, the target and path the confirm showed (QA-1846: another
    /// member to the same target, or another path, asks again). The engine
    /// re-checks every member's **rendered** request right before it is
    /// sent (QA-1845).
    pub(super) fn cast_group(
        &mut self,
        confirmed: Option<(GroupId, Vec<Allowed>)>,
        cx: &mut ToolCx,
    ) {
        let Some(id) = self.set.active_id() else {
            cx.toast_keys(super::NO_REQUEST, ToastLevel::Info);
            return;
        };
        let Some(g) = self.set.group_of(id).cloned() else {
            cx.toast_keys(NOT_IN_GROUP, ToastLevel::Info);
            return;
        };
        if confirmed.as_ref().is_some_and(|(c, _)| *c != g.id()) {
            return;
        }
        let Some(engine) = self.engine(cx) else {
            if cx.engine().is_some() {
                cx.toast("Sending is unavailable · see log", ToastLevel::Error);
            } else {
                cx.toast("The engine is still starting · try again", ToastLevel::Info);
            }
            return;
        };
        let scope = self.redirect_scope(cx);
        let in_scope = |t: &Target, r: &HttpMessage| scope_ok(scope.as_ref(), t, r);
        let accepted: Vec<Allowed> = confirmed.map(|(_, t)| t).unwrap_or_default();
        // The members this cast sends (`one request`: the shown one).
        let cast: Vec<TabId> = if g.mode() == GroupMode::OneRequest {
            vec![id]
        } else {
            g.members().iter().map(|m| m.tab).collect()
        };
        // Out of scope and not accepted as shown: ask (again).
        let out: Vec<Allowed> = cast
            .iter()
            .filter_map(|t| self.set.tab(*t))
            .filter_map(|t| {
                let target = t.target()?;
                let r = t.cast_template(); // what the engine checks (QA-1920)
                let ok =
                    in_scope(target, r) || accepted.iter().any(|a| a.allows(t.id(), target, r));
                (!ok).then(|| Allowed::of(t.id(), target, r))
            })
            .collect();
        if !out.is_empty() {
            let dialog = cast_group_confirm(cast.len(), &out);
            self.asked.ask(&dialog, Asked::CastGroupAnyway(g.id(), out));
            cx.request(AppRequest::Confirm(Box::new(dialog)));
            return;
        }
        // The opt-in length fix, visibly, in each member's editor first.
        for t in &cast {
            self.fix_length_before_send(*t);
        }
        let allow = move |tab: TabId, t: &Target, r: &HttpMessage| {
            scope_ok(scope.as_ref(), t, r) || accepted.iter().any(|a| a.allows(tab, t, r))
        };
        match engine.send_group(&mut self.set, g.id(), id, allow) {
            Ok(handle) => {
                for (tab, _) in handle.members() {
                    if let Some(ui) = self.tabs.get_mut(tab) {
                        ui.cancelling = false;
                        ui.not_sent = None;
                        ui.edited = false;
                        ui.forked_from = None;
                    }
                }
            }
            Err(e) => {
                let level = match e {
                    GroupCastError::NotAtOnce { .. }
                    | GroupCastError::NotYetCaptured { .. }
                    | GroupCastError::OutOfScope(_) => ToastLevel::Warn,
                    _ => ToastLevel::Error,
                };
                cx.toast(display_text(&format!("Not cast · {e}"), TOAST_CELLS), level);
            }
        }
    }

    // ---- Mark rows over the bench ------------------------------------------

    /// Marks or unmarks the shown item, then shows the next bench item (a
    /// run is `space space space`).
    pub(super) fn mark_toggle(&mut self) {
        let Some(id) = self.set.active_id() else {
            return;
        };
        if !self.marks.remove(&id) {
            self.marks.insert(id);
        }
        let order: Vec<usize> = bench_order(&self.set).into_iter().map(|e| e.0).collect();
        let at = self.set.active_index();
        let next = order
            .iter()
            .position(|i| Some(*i) == at)
            .and_then(|p| order.get(p + 1));
        if let Some(t) = next
            .and_then(|i| self.set.tabs().get(*i))
            .map(RecastTab::id)
        {
            self.set.activate(t);
            self.target_edit = None;
        }
    }

    // ---- the dialog ----------------------------------------------------------

    /// One action while the dialog is open.
    fn dialog_step(&mut self, action: &Action, cx: &mut ToolCx) {
        let Some(dialog) = self.group_dialog.as_mut() else {
            return;
        };
        let next = match dialog {
            GroupDialog::Add(a) => add_step(a, action),
            GroupDialog::Edit(e) => edit_step(e, action),
        };
        match next {
            Next::Stay => {}
            Next::Close => self.group_dialog = None,
            Next::Add => self.apply_add(cx),
            Next::Done => self.apply_edit_dialog(cx),
            Next::Remove => self.remove_shown(cx),
            Next::Delete => {
                if let Some(GroupDialog::Edit(e)) = &self.group_dialog {
                    if let Some(g) = self.set.group(e.group).cloned() {
                        self.ask_delete_group(&g, cx);
                    }
                }
            }
        }
    }

    /// `[ Add ]` / `[ Move and add ]`.
    fn apply_add(&mut self, cx: &mut ToolCx) {
        let Some(GroupDialog::Add(a)) = self.group_dialog.clone() else {
            return;
        };
        let gid = match a.groups.get(a.choice) {
            Some((gid, _)) => *gid,
            None => match self.set.new_group(Some(a.name.text()), a.mode) {
                Ok(gid) => gid,
                Err(e) => {
                    self.set_add_error(e.to_string());
                    return;
                }
            },
        };
        let mut added = 0;
        for tab in &a.tabs {
            match self.set.add_to_group(gid, *tab) {
                Ok(_) => added += 1,
                Err(e) => {
                    self.set_add_error(e.to_string());
                    // A new group nothing joined is not kept.
                    if added == 0 && a.groups.get(a.choice).is_none() {
                        self.set.delete_group(gid);
                    }
                    if added > 0 {
                        break;
                    }
                    return;
                }
            }
        }
        self.group_dialog = None;
        let name = self
            .set
            .group(gid)
            .map(|g| g.name().to_owned())
            .unwrap_or_default();
        let what = if added == 1 {
            String::new()
        } else {
            format!("{added} items ")
        };
        cx.toast(
            display_text(
                &format!("Added {what}to {name} · nothing sent"),
                TOAST_CELLS,
            ),
            ToastLevel::Success,
        );
    }

    fn set_add_error(&mut self, e: String) {
        if let Some(GroupDialog::Add(a)) = self.group_dialog.as_mut() {
            a.error = Some(e);
        }
    }

    /// `[ Done ]`: applies the working copy to the group.
    fn apply_edit_dialog(&mut self, cx: &mut ToolCx) {
        let Some(GroupDialog::Edit(e)) = self.group_dialog.clone() else {
            return;
        };
        let gid = e.group;
        let Some(before) = self.set.group(gid).cloned() else {
            self.group_dialog = None;
            return;
        };
        self.set.rename_group(gid, e.name.text());
        self.set.set_group_mode(gid, e.mode);
        self.set.set_shared_cookies(gid, e.cookies);
        for (m, _, _) in &e.members {
            self.set.set_member_cookies(m.tab, m.use_cookie_jar);
        }
        let keep: Vec<TabId> = e.members.iter().map(|(m, _, _)| m.tab).collect();
        for m in before.members() {
            if !keep.contains(&m.tab) {
                self.set.remove_from_group(m.tab);
            }
        }
        for (want, (m, _, _)) in e.members.iter().enumerate() {
            let at = self.set.group(gid).and_then(|g| g.position(m.tab));
            if let Some(at) = at {
                let delta = isize::try_from(want).unwrap_or(0) - isize::try_from(at).unwrap_or(0);
                self.set.move_member(m.tab, delta);
            }
            if let Err(err) = self.set.set_captures(m.tab, m.captures.clone()) {
                cx.toast(
                    display_text(&err.to_string(), TOAST_CELLS),
                    ToastLevel::Warn,
                );
            }
        }
        self.group_dialog = None;
    }

    /// `[ Remove this item ]`: out of the group at once (nothing is lost).
    fn remove_shown(&mut self, cx: &mut ToolCx) {
        let Some(GroupDialog::Edit(e)) = self.group_dialog.clone() else {
            return;
        };
        let tab = e.members.get(e.selected).map_or(e.shown, |(m, _, _)| m.tab);
        let title = self.set.tab(tab).map(RecastTab::title).unwrap_or_default();
        let name = self
            .set
            .group(e.group)
            .map(|g| g.name().to_owned())
            .unwrap_or_default();
        self.set.remove_from_group(tab);
        self.group_dialog = None;
        cx.toast(
            display_text(&format!("Removed {title} from {name}"), TOAST_CELLS),
            ToastLevel::Info,
        );
    }

    /// Recomputes every tab's change marks (`recast.md` §A.5): only under
    /// the lens shell, only for a tab that keeps its original bytes, cached
    /// by the shown buffer so typing recomputes once per edit (never in
    /// `render`). Bounded by `hexe_core::recast::marks`. A small request is
    /// diffed at once; a larger one off the UI thread (QA-1847: up to 4 MiB
    /// / 100k lines), one job per tab at a time, the old marks shown until
    /// the new ones land ([`Self::land_marks`]).
    pub(super) fn sync_marks(&mut self) {
        self.land_marks(std::time::Instant::now());
        for (id, ui) in &mut self.tabs {
            let Some(tab) = self.set.tab(*id) else {
                continue;
            };
            let shown = ui.request.message();
            let key = super::buf(shown);
            let (true, Some(orig)) = (self.lens, tab.original()) else {
                ui.marks_key = None;
                ui.marks_job = None;
                ui.request.set_line_marks(None);
                continue;
            };
            if ui.marks_key == Some(key) {
                continue;
            }
            ui.marks_key = Some(key);
            if orig.len().max(shown.len()) <= INLINE_MARK_BYTES {
                ui.marks_job = None;
                let marks = changed_lines(orig.as_bytes(), shown.as_bytes());
                ui.request.set_line_marks(marks.map(Arc::new));
                continue;
            }
            // One job per tab: a newer buffer waits for the running one,
            // then `land_marks` starts it.
            if ui.marks_job.is_none() {
                ui.marks_job = Some(key);
                self.group_ui
                    .spawn_marks(*id, key, orig.clone(), shown.clone());
            }
        }
        self.sync_vars();
    }

    /// Applies the change-mark jobs that finished (QA-1847): a result for
    /// the buffer still shown replaces the marks; a stale one starts the job
    /// for the buffer shown now.
    pub(super) fn land_marks(&mut self, now: std::time::Instant) {
        while let Some(done) = self.group_ui.try_recv() {
            let Some(ui) = self.tabs.get_mut(&done.tab) else {
                continue;
            };
            if ui.marks_job != Some(done.key) {
                continue;
            }
            ui.marks_job = None;
            if ui.marks_key == Some(done.key) {
                ui.request.set_line_marks(done.marks.map(Arc::new));
                continue;
            }
            // Edited meanwhile: diff the buffer shown now.
            let (Some(tab), Some(key)) = (self.set.tab(done.tab), ui.marks_key) else {
                continue;
            };
            if let Some(orig) = tab.original() {
                ui.marks_job = Some(key);
                let shown = ui.request.message().clone();
                self.group_ui
                    .spawn_marks(done.tab, key, orig.clone(), shown);
            }
        }
        self.group_ui.rearm(now);
    }
}

/// Largest request (either side) whose change marks are diffed on the UI
/// thread; larger ones go to a worker (QA-1847).
pub(crate) const INLINE_MARK_BYTES: usize = 64 * 1024;

/// How often finished change-mark jobs are picked up.
const MARKS_POLL: std::time::Duration = std::time::Duration::from_millis(30);

/// The change marks of `current` against `original`, `None` when there are
/// none to draw.
fn changed_lines(original: &[u8], current: &[u8]) -> Option<Vec<usize>> {
    hexe_core::recast::marks::changed_lines(original, current).filter(|m| !m.is_empty())
}

/// A finished change-mark job.
#[derive(Debug)]
pub(crate) struct MarksDone {
    tab: TabId,
    key: (usize, usize),
    marks: Option<Vec<usize>>,
}

/// Per-session group UI state: collapsed bench groups and the change-mark
/// workers' channel.
#[derive(Debug)]
pub(crate) struct GroupUi {
    /// Bench groups drawn collapsed (`▶`), this session only.
    pub(crate) collapsed: BTreeSet<GroupId>,
    tx: std::sync::mpsc::Sender<MarksDone>,
    rx: std::sync::mpsc::Receiver<MarksDone>,
    /// Jobs running.
    running: usize,
    /// When to look for finished jobs (while any run).
    due: Option<std::time::Instant>,
}

impl Default for GroupUi {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            collapsed: BTreeSet::new(),
            tx,
            rx,
            running: 0,
            due: None,
        }
    }
}

impl GroupUi {
    /// When the app timer should next call [`Recast::land_marks`].
    pub(crate) fn deadline(&self) -> Option<std::time::Instant> {
        self.due
    }

    /// True while a change-mark job runs.
    #[cfg(test)]
    pub(crate) fn marks_pending(&self) -> bool {
        self.running > 0
    }

    /// Diffs `current` against `original` on a worker (tokio's blocking
    /// pool when there is a runtime, else a thread); the result comes back
    /// through the channel.
    fn spawn_marks(
        &mut self,
        tab: TabId,
        key: (usize, usize),
        original: HttpMessage,
        current: HttpMessage,
    ) {
        let tx = self.tx.clone();
        let job = move || {
            let marks = changed_lines(original.as_bytes(), current.as_bytes());
            // A closed channel: the tool is gone.
            let _ = tx.send(MarksDone { tab, key, marks });
        };
        let started = match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                drop(rt.spawn_blocking(job));
                true
            }
            Err(_) => std::thread::Builder::new()
                .name("hexe-recast-marks".into())
                .spawn(job)
                .is_ok(),
        };
        if started {
            self.running += 1;
            self.due
                .get_or_insert_with(|| std::time::Instant::now() + MARKS_POLL);
        }
    }

    fn try_recv(&mut self) -> Option<MarksDone> {
        let done = self.rx.try_recv().ok()?;
        self.running = self.running.saturating_sub(1);
        Some(done)
    }

    fn rearm(&mut self, now: std::time::Instant) {
        self.due = (self.running > 0).then(|| now + MARKS_POLL);
    }
}

/// The app's scope reading for a cast: no scope (engine not started) or an
/// empty one means everything; excludes still apply.
fn scope_ok(scope: Option<&Arc<hexe_core::scope::Scope>>, t: &Target, r: &HttpMessage) -> bool {
    scope.is_none_or(|s| s.request_in_scope_or_everything(t, r))
}

/// One out-of-scope member the user said `Cast anyway` to (QA-1846): the
/// member, and the target and path the confirm showed. Nothing else is
/// allowed by it — not another member to the same target, not this member
/// with another path (also after rendering, QA-1845).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Allowed {
    tab: TabId,
    target: Target,
    path: Vec<u8>,
}

impl Allowed {
    fn of(tab: TabId, target: &Target, r: &HttpMessage) -> Self {
        Self {
            tab,
            target: target.clone(),
            path: r.path().unwrap_or_default().to_vec(),
        }
    }

    fn allows(&self, tab: TabId, target: &Target, r: &HttpMessage) -> bool {
        self.tab == tab && self.target == *target && r.path().unwrap_or_default() == self.path
    }

    /// `http://host:port/path`, as the confirm shows it.
    fn shown(&self) -> String {
        format!("{}{}", self.target, String::from_utf8_lossy(&self.path))
    }
}

/// `Cast group?` (`recast.md` §B.6): lists the out-of-scope members as
/// target and path (what the yes covers), `[ Cancel ]` the default.
pub(crate) fn cast_group_confirm(n: usize, out: &[Allowed]) -> Dialog {
    let lead = if out.len() == 1 {
        format!("1 of {n} items is out of scope:")
    } else {
        format!("{} of {n} items are out of scope:", out.len())
    };
    let mut lines = vec![lead];
    const SHOWN: usize = 4;
    for a in out.iter().take(SHOWN) {
        lines.push(display_text(&format!("  {}", a.shown()), 60));
    }
    if out.len() > SHOWN {
        lines.push(format!("  and {} more", out.len() - SHOWN));
    }
    lines.push("Nothing is sent unless you cast anyway; only these, as shown.".to_owned());
    Dialog::destructive(
        ToolId::Recast,
        "Cast group?",
        lines,
        ("casts it", "sends nothing"),
        "Cast anyway",
        Action::RecastGroup(GroupCmd::Cast),
    )
}

/// `Not in a group · … adds it`.
pub(crate) const NOT_IN_GROUP: &str = "Not in a group · {recast.group_dialog} adds it";

/// What a dialog step asks the tool to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Stay,
    Close,
    Add,
    Done,
    Remove,
    Delete,
}

fn plain(action: &Action, key: Key) -> bool {
    matches!(action, Action::Key(c) if c.mods == Mods::NONE && c.key == key)
}

/// A key that flips or cycles the focused choice: Space, ←, →.
fn flips(action: &Action) -> bool {
    plain(action, Key::Char(' ')) || plain(action, Key::Left) || plain(action, Key::Right)
}

fn add_fields(a: &AddDialog) -> Vec<AddField> {
    let new = a.choice >= a.groups.len();
    let mut v = vec![AddField::Choice];
    if new {
        v.extend([AddField::Name, AddField::Mode]);
    }
    v.extend([AddField::Add, AddField::Cancel]);
    v
}

fn add_step(a: &mut AddDialog, action: &Action) -> Next {
    let fields = add_fields(a);
    let at = fields.iter().position(|f| *f == a.focus).unwrap_or(0);
    let choices = a.groups.len() + 1;
    match action {
        Action::Cancel => return Next::Close,
        Action::FocusNext | Action::FocusPrev => {
            let n = fields.len();
            let to = if *action == Action::FocusNext {
                (at + 1) % n
            } else {
                (at + n - 1) % n
            };
            a.focus = fields.get(to).copied().unwrap_or(AddField::Choice);
            return Next::Stay;
        }
        Action::RecastGroup(GroupCmd::Press(p)) => {
            return match *p {
                DialogPress::Field(i) => {
                    if let Some(f) = fields.get(i) {
                        a.focus = *f;
                    }
                    Next::Stay
                }
                DialogPress::Row(i) => {
                    a.choice = i.min(choices - 1);
                    a.focus = AddField::Choice;
                    Next::Stay
                }
                DialogPress::Button(DialogButton::Add) => Next::Add,
                DialogPress::Button(DialogButton::Cancel) => Next::Close,
                DialogPress::Button(DialogButton::CycleMode) => {
                    a.mode = next_mode(a.mode);
                    a.focus = AddField::Mode;
                    Next::Stay
                }
                _ => Next::Stay,
            };
        }
        _ => {}
    }
    match a.focus {
        AddField::Name => match a.name.handle(action) {
            InputOutcome::Commit => Next::Add,
            InputOutcome::Cancel => Next::Close,
            InputOutcome::Edited | InputOutcome::Ignored => Next::Stay,
        },
        AddField::Choice if plain(action, Key::Down) || plain(action, Key::Right) => {
            a.choice = (a.choice + 1).min(choices - 1);
            Next::Stay
        }
        AddField::Choice if plain(action, Key::Up) || plain(action, Key::Left) => {
            a.choice = a.choice.saturating_sub(1);
            Next::Stay
        }
        AddField::Mode if flips(action) => {
            a.mode = next_mode(a.mode);
            Next::Stay
        }
        AddField::Cancel if *action == Action::Confirm => Next::Close,
        _ if *action == Action::Confirm => Next::Add,
        _ => Next::Stay,
    }
}

fn edit_step(e: &mut EditDialog, action: &Action) -> Next {
    if let Some(c) = e.capture.as_mut() {
        return match capture_step(c, action) {
            CapNext::Stay => Next::Stay,
            CapNext::Close => {
                e.capture = None;
                Next::Stay
            }
            CapNext::Save => {
                let def = CaptureDef::new(c.name.text().trim(), c.from, c.expr.text());
                let Some((m, _, _)) = e.members.get_mut(e.selected) else {
                    e.capture = None;
                    return Next::Stay;
                };
                if m.captures.len() >= hexe_core::recast::group::MAX_CAPTURES {
                    c.error = Some(format!(
                        "Up to {} captures per item",
                        hexe_core::recast::group::MAX_CAPTURES
                    ));
                    return Next::Stay;
                }
                match def.validate() {
                    Ok(()) => {
                        m.captures.push(def);
                        e.capture = None;
                    }
                    Err(err) => c.error = Some(err.to_string()),
                }
                Next::Stay
            }
        };
    }
    let at = EDIT_FIELDS.iter().position(|f| *f == e.focus).unwrap_or(0);
    let n = e.members.len();
    match action {
        Action::Cancel => return Next::Close,
        // Reorder and remove: keymap actions (`[recast_group]`), read live
        // by the footer.
        Action::RecastGroup(GroupCmd::MemberUp) => {
            if e.selected > 0 && e.selected < n {
                e.members.swap(e.selected, e.selected - 1);
                e.selected -= 1;
            }
            e.focus = EditField::Items;
            return Next::Stay;
        }
        Action::RecastGroup(GroupCmd::MemberDown) => {
            if e.selected + 1 < n {
                e.members.swap(e.selected, e.selected + 1);
                e.selected += 1;
            }
            e.focus = EditField::Items;
            return Next::Stay;
        }
        Action::RecastGroup(GroupCmd::MemberRemove) => {
            if e.selected < n {
                e.members.remove(e.selected);
                e.selected = e.selected.min(e.members.len().saturating_sub(1));
            }
            e.focus = EditField::Items;
            return Next::Stay;
        }
        Action::FocusNext | Action::FocusPrev => {
            let k = EDIT_FIELDS.len();
            let to = if *action == Action::FocusNext {
                (at + 1) % k
            } else {
                (at + k - 1) % k
            };
            e.focus = EDIT_FIELDS.get(to).copied().unwrap_or(EditField::Name);
            return Next::Stay;
        }
        Action::RecastGroup(GroupCmd::Press(p)) => {
            return match *p {
                DialogPress::Field(i) => {
                    if let Some(f) = EDIT_FIELDS.get(i) {
                        e.focus = *f;
                    }
                    Next::Stay
                }
                DialogPress::Row(i) => {
                    e.selected = i.min(n.saturating_sub(1));
                    e.focus = EditField::Items;
                    Next::Stay
                }
                DialogPress::Swallow => Next::Stay,
                DialogPress::DropCapture(i) => {
                    if let Some((m, _, _)) = e.members.get_mut(e.selected) {
                        if i < m.captures.len() {
                            m.captures.remove(i);
                        }
                    }
                    Next::Stay
                }
                DialogPress::Button(b) => edit_button(e, b),
            };
        }
        _ => {}
    }
    match e.focus {
        EditField::Name => match e.name.handle(action) {
            InputOutcome::Commit => Next::Done,
            InputOutcome::Cancel => Next::Close,
            InputOutcome::Edited | InputOutcome::Ignored => Next::Stay,
        },
        EditField::Mode if flips(action) => {
            e.mode = next_mode(e.mode);
            Next::Stay
        }
        EditField::Cookies if flips(action) => {
            e.cookies = !e.cookies;
            Next::Stay
        }
        EditField::ItemCookies if flips(action) || *action == Action::Confirm => {
            edit_button(e, DialogButton::ToggleItemCookies)
        }
        EditField::Items if plain(action, Key::Up) => {
            e.selected = e.selected.saturating_sub(1);
            Next::Stay
        }
        EditField::Items if plain(action, Key::Down) => {
            e.selected = (e.selected + 1).min(n.saturating_sub(1));
            Next::Stay
        }
        EditField::AddCapture if *action == Action::Confirm => {
            edit_button(e, DialogButton::AddCapture)
        }
        EditField::Remove if *action == Action::Confirm => Next::Remove,
        EditField::Delete if *action == Action::Confirm => Next::Delete,
        EditField::Cancel if *action == Action::Confirm => Next::Close,
        _ if *action == Action::Confirm => Next::Done,
        _ => Next::Stay,
    }
}

fn edit_button(e: &mut EditDialog, b: DialogButton) -> Next {
    match b {
        DialogButton::Done => Next::Done,
        DialogButton::RemoveItem => Next::Remove,
        DialogButton::DeleteGroup => Next::Delete,
        DialogButton::Cancel => Next::Close,
        DialogButton::CycleMode => {
            e.mode = next_mode(e.mode);
            e.focus = EditField::Mode;
            Next::Stay
        }
        DialogButton::ToggleCookies => {
            e.cookies = !e.cookies;
            e.focus = EditField::Cookies;
            Next::Stay
        }
        DialogButton::ToggleItemCookies => {
            if let Some((m, _, _)) = e.members.get_mut(e.selected) {
                m.use_cookie_jar = !m.use_cookie_jar;
            }
            e.focus = EditField::ItemCookies;
            Next::Stay
        }
        DialogButton::AddCapture => {
            if !e.members.is_empty() {
                e.capture = Some(CaptureForm {
                    name: LineInput::new(""),
                    from: CaptureWhere::Regex,
                    expr: LineInput::new(""),
                    focus: 0,
                    error: None,
                });
            }
            Next::Stay
        }
        _ => Next::Stay,
    }
}

enum CapNext {
    Stay,
    Close,
    Save,
}

fn capture_step(c: &mut CaptureForm, action: &Action) -> CapNext {
    match action {
        Action::Cancel => return CapNext::Close,
        Action::FocusNext => {
            c.focus = (c.focus + 1) % 5;
            return CapNext::Stay;
        }
        Action::FocusPrev => {
            c.focus = (c.focus + 4) % 5;
            return CapNext::Stay;
        }
        Action::RecastGroup(GroupCmd::Press(p)) => {
            return match *p {
                DialogPress::Field(i) => {
                    c.focus = i.min(4);
                    CapNext::Stay
                }
                DialogPress::Button(DialogButton::SaveCapture) => CapNext::Save,
                DialogPress::Button(DialogButton::CancelCapture) => CapNext::Close,
                DialogPress::Button(DialogButton::CycleWhere) => {
                    c.from = next_where(c.from);
                    c.focus = 1;
                    CapNext::Stay
                }
                _ => CapNext::Stay,
            };
        }
        _ => {}
    }
    let input = match c.focus {
        0 => Some(&mut c.name),
        2 => Some(&mut c.expr),
        _ => None,
    };
    if let Some(input) = input {
        return match input.handle(action) {
            InputOutcome::Commit => CapNext::Save,
            InputOutcome::Cancel => CapNext::Close,
            InputOutcome::Edited => {
                c.error = None;
                CapNext::Stay
            }
            InputOutcome::Ignored => CapNext::Stay,
        };
    }
    match c.focus {
        1 if flips(action) => {
            c.from = next_where(c.from);
            CapNext::Stay
        }
        4 if *action == Action::Confirm => CapNext::Close,
        _ if *action == Action::Confirm => CapNext::Save,
        _ => CapNext::Stay,
    }
}

// ---- drawing -------------------------------------------------------------

fn press(p: DialogPress) -> Action {
    Action::RecastGroup(GroupCmd::Press(p))
}

fn frame_box(
    area: Rect,
    w: u16,
    h: u16,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Rect {
    let rect = super::render::place(area, w, h);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus))
        .title(Span::styled(" Group ", theme.accented()))
        .style(Style::default().bg(theme.surface).fg(theme.text));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.push(rect, HitTarget::Overlay);
    inner
}

/// One line of the dialog at `row`, the `▸` cue when `focused`, a click on
/// it running `click`.
#[allow(clippy::too_many_arguments)]
fn row_line(
    inner: Rect,
    row: u16,
    focused: bool,
    spans: Vec<Span<'static>>,
    click: Option<Action>,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if row >= inner.height {
        return;
    }
    let r = Rect::new(inner.x, inner.y + row, inner.width, 1);
    let mut line = vec![Span::styled(
        if focused { "▸ " } else { "  " },
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD),
    )];
    line.extend(spans);
    frame.render_widget(Paragraph::new(Line::from(line)), r);
    if let Some(a) = click {
        hits.push(r, HitTarget::Button(Box::new(a)));
    }
}

/// Buttons on `row`; `focus` is the index of the focused one, `default` the
/// default's.
#[allow(clippy::too_many_arguments)]
fn button_row(
    inner: Rect,
    row: u16,
    indent: u16,
    lead: &str,
    items: &[(&str, DialogButton)],
    focus: Option<usize>,
    default: usize,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if row >= inner.height {
        return;
    }
    let mut x = inner.x.saturating_add(indent);
    if !lead.is_empty() {
        let w = width(lead).min(inner.right().saturating_sub(x));
        frame.render_widget(
            Paragraph::new(Span::styled(lead.to_owned(), theme.muted())),
            Rect::new(x, inner.y + row, w, 1),
        );
        x = x.saturating_add(w).saturating_add(1);
    }
    for (i, (label, b)) in items.iter().enumerate() {
        let text = format!("[ {label} ]");
        let w = width(&text).min(inner.right().saturating_sub(x));
        if w == 0 {
            break;
        }
        let mut style = theme.button(false, i == default);
        if focus == Some(i) {
            style = style.add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
        }
        let r = Rect::new(x, inner.y + row, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), r);
        hits.push(
            r,
            HitTarget::ReleaseButton(Box::new(press(DialogPress::Button(*b)))),
        );
        x = x.saturating_add(w).saturating_add(2);
    }
}

fn input_field(
    input: &LineInput,
    focused: bool,
    x: u16,
    y: u16,
    cells: u16,
    frame: &mut Frame,
    theme: &Theme,
) {
    let base = Style::default()
        .fg(theme.text)
        .bg(theme.bg)
        .add_modifier(Modifier::UNDERLINED);
    if focused {
        let (spans, caret) = super::render::input_spans(input, cells, base, theme);
        frame.render_widget(Paragraph::new(Line::from(spans)), Rect::new(x, y, cells, 1));
        frame.set_cursor_position(Position::new(x.saturating_add(caret), y));
    } else {
        let text = ellipsize(&display_text(input.text(), cells), cells);
        frame.render_widget(
            Paragraph::new(Span::styled(text, Style::default().fg(theme.text))),
            Rect::new(x, y, cells, 1),
        );
    }
}

/// Draws the open dialog over `area` (the Recast area) and records its hit
/// regions. Pure.
pub(crate) fn render_dialog(
    d: &GroupDialog,
    set: &RecastSet,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &crate::tools::RenderCx,
) {
    let theme = cx.theme;
    frame
        .buffer_mut()
        .set_style(area, Style::default().fg(theme.border));
    hits.push(area, HitTarget::Backdrop);
    let w = area.width.saturating_sub(4).min(DIALOG_MAX);
    match d {
        GroupDialog::Add(a) => render_add(a, area, w, frame, hits, theme),
        GroupDialog::Edit(e) => {
            // The working copy's mode and order (QA-1920): the `✗` shows
            // as soon as the mode or the order makes a read impossible.
            let members: Vec<GroupMember> = e.members.iter().map(|(m, _, _)| m.clone()).collect();
            let problem = members_problem(set, e.mode, &members, e.shown);
            let hint = items_hint(cx);
            render_edit(e, area, w, frame, hits, theme, &hint, problem.as_ref());
        }
    }
}

/// Most rows a mode's note takes in the dialog.
const NOTE_ROWS: usize = 2;

/// A ` · `-joined `note` in rows of at most `room` cells, giving way in
/// whole parts (QA-1923): parts share a row while they fit, the next part
/// starts a row, at most [`NOTE_ROWS`] rows; a part that fits nowhere is
/// left out, never cut.
pub(crate) fn note_rows(note: &str, room: u16) -> Vec<String> {
    let mut rows: Vec<String> = Vec::new();
    for part in note.split(" · ") {
        if width(part) > room {
            break;
        }
        let full = rows.len() >= NOTE_ROWS;
        match rows.last_mut() {
            Some(last) if width(last) + 3 + width(part) <= room => {
                last.push_str(" · ");
                last.push_str(part);
            }
            _ if !full => rows.push(part.to_owned()),
            _ => break,
        }
    }
    rows
}

/// The items list's key hint, from the live keymap (`shift+↑/shift+↓
/// reorder · Del removes ·`); a command with no binding is left out.
pub(crate) fn items_hint(cx: &crate::tools::RenderCx) -> String {
    use crate::keymap::Context;
    let chain = [Context::RecastGroup, Context::Recast];
    let key = |c: GroupCmd| cx.labels.primary_compact(&Action::RecastGroup(c), &chain);
    let mut parts = Vec::new();
    match (key(GroupCmd::MemberUp), key(GroupCmd::MemberDown)) {
        (Some(u), Some(d)) => parts.push(format!("{u}/{d} reorder")),
        (Some(k), None) | (None, Some(k)) => parts.push(format!("{k} reorders")),
        (None, None) => {}
    }
    if let Some(k) = key(GroupCmd::MemberRemove) {
        parts.push(format!("{k} removes"));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("{} ·", parts.join(" · "))
    }
}

fn render_add(
    a: &AddDialog,
    area: Rect,
    w: u16,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let new = a.choice >= a.groups.len();
    let list = a.groups.len() + 1;
    let note: Vec<String> = match a.mode.note() {
        Some(n) if new => note_rows(n, w.saturating_sub(2 + 14)),
        _ => Vec::new(),
    };
    let note_h = u16::try_from(note.len()).unwrap_or(0);
    let h = u16::try_from(list).unwrap_or(16).min(10) + 6 + if new { 2 } else { 0 } + note_h;
    let inner = frame_box(area, w, h, frame, hits, theme);
    if inner.height == 0 {
        return;
    }
    let fields = add_fields(a);
    let fi = |f: AddField| fields.iter().position(|x| *x == f).unwrap_or(0);
    let muted = theme.muted();
    let text = Style::default().fg(theme.text);
    let head = format!("Add {} to", a.what);
    let label_w = width(&head) + 3;
    let mut row = 1u16;
    // The choices: existing groups, then New group…
    let names: Vec<String> = a
        .groups
        .iter()
        .map(|(_, n)| display_text(n, 28))
        .chain(["New group…".to_owned()])
        .collect();
    for (i, name) in names.iter().enumerate() {
        let chosen = i == a.choice;
        let lead = if i == 0 {
            Span::styled(format!("{head}   "), text)
        } else {
            Span::raw(" ".repeat(usize::from(label_w)))
        };
        let mark = if chosen { " ▾" } else { "" };
        let style = if chosen {
            text.add_modifier(Modifier::BOLD)
        } else {
            muted
        };
        row_line(
            inner,
            row,
            i == 0 && a.focus == AddField::Choice,
            vec![lead, Span::styled(format!("{name}{mark}"), style)],
            Some(press(DialogPress::Row(i))),
            frame,
            hits,
            theme,
        );
        row += 1;
        if row >= inner.height.saturating_sub(3) {
            break;
        }
    }
    if new {
        let y = inner.y + row;
        row_line(
            inner,
            row,
            a.focus == AddField::Name,
            vec![Span::styled("Name        ", muted)],
            Some(press(DialogPress::Field(fi(AddField::Name)))),
            frame,
            hits,
            theme,
        );
        input_field(
            &a.name,
            a.focus == AddField::Name,
            inner.x + 14,
            y,
            inner.width.saturating_sub(16).min(40),
            frame,
            theme,
        );
        row += 1;
        row_line(
            inner,
            row,
            a.focus == AddField::Mode,
            vec![
                Span::styled("Mode        ", muted),
                Span::styled(format!("{} ▾", a.mode.label()), text),
            ],
            Some(press(DialogPress::Button(DialogButton::CycleMode))),
            frame,
            hits,
            theme,
        );
        row += 1;
        // What `at once, single packet` really does, beside its name.
        for part in &note {
            row_line(
                inner,
                row,
                false,
                vec![Span::styled(format!("            {part}"), muted)],
                None,
                frame,
                hits,
                theme,
            );
            row += 1;
        }
    }
    row += 1;
    if a.moving > 0 {
        let n = a.tabs.len();
        let note = if a.moving == 1 && n == 1 {
            "It is in another group; it moves here.".to_owned()
        } else {
            format!("{} of {n} are in other groups; they move here.", a.moving)
        };
        row_line(
            inner,
            row.saturating_sub(1),
            false,
            vec![Span::styled(note, Style::default().fg(theme.warn))],
            None,
            frame,
            hits,
            theme,
        );
    }
    if let Some(err) = &a.error {
        row_line(
            inner,
            row.saturating_sub(1),
            false,
            vec![Span::styled(err.clone(), Style::default().fg(theme.danger))],
            None,
            frame,
            hits,
            theme,
        );
    }
    let add = if a.moving > 0 { "Move and add" } else { "Add" };
    let focus = match a.focus {
        AddField::Add => Some(0),
        AddField::Cancel => Some(1),
        _ => None,
    };
    button_row(
        inner,
        row.min(inner.height.saturating_sub(1)),
        2,
        "Nothing is sent.",
        &[(add, DialogButton::Add), ("Cancel", DialogButton::Cancel)],
        focus,
        0,
        frame,
        hits,
        theme,
    );
}

fn status_span(s: RowStatus, theme: &Theme) -> Span<'static> {
    match s {
        RowStatus::InScope => Span::styled("in scope", theme.muted()),
        RowStatus::OutOfScope => Span::styled("out of scope", Style::default().fg(theme.warn)),
        RowStatus::NoTarget => Span::styled("no target", Style::default().fg(theme.warn)),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_edit(
    e: &EditDialog,
    area: Rect,
    w: u16,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
    hint: &str,
    problem: Option<&(TabId, String)>,
) {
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
    let inner = frame_box(area, w, h, frame, hits, theme);
    if inner.height == 0 {
        return;
    }
    let fi = |f: EditField| EDIT_FIELDS.iter().position(|x| *x == f).unwrap_or(0);
    let muted = theme.muted();
    let text = Style::default().fg(theme.text);
    let cap_open = e.capture.is_some();
    let focus = |f: EditField| !cap_open && e.focus == f;
    // Name.
    row_line(
        inner,
        0,
        focus(EditField::Name),
        vec![Span::styled("Name        ", muted)],
        Some(press(DialogPress::Field(fi(EditField::Name)))),
        frame,
        hits,
        theme,
    );
    input_field(
        &e.name,
        focus(EditField::Name),
        inner.x + 14,
        inner.y,
        inner.width.saturating_sub(16).min(40),
        frame,
        theme,
    );
    // Mode and Cookies shared.
    let mode = format!("{} ▾", e.mode.label());
    let mode_w = width(&mode);
    row_line(
        inner,
        1,
        focus(EditField::Mode) || focus(EditField::Cookies),
        vec![
            Span::styled("Mode        ", muted),
            Span::styled(
                mode,
                if focus(EditField::Mode) {
                    text.add_modifier(Modifier::UNDERLINED)
                } else {
                    text
                },
            ),
        ],
        Some(press(DialogPress::Button(DialogButton::CycleMode))),
        frame,
        hits,
        theme,
    );
    let cx0 = inner.x + 14 + mode_w + 4;
    if cx0 + 20 <= inner.right() && inner.height > 1 {
        let on = if e.cookies { "on" } else { "off" };
        let style = if focus(EditField::Cookies) {
            text.add_modifier(Modifier::UNDERLINED)
        } else {
            text
        };
        let r = Rect::new(cx0, inner.y + 1, inner.right().saturating_sub(cx0), 1);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("Cookies shared  ", muted),
                Span::styled(on, style),
            ])),
            r,
        );
        hits.push(
            r,
            HitTarget::Button(Box::new(press(DialogPress::Button(
                DialogButton::ToggleCookies,
            )))),
        );
    }
    // What `at once, single packet` really does, beside its name (row 2,
    // otherwise blank; row 3 too when it takes two).
    for (i, part) in note.iter().enumerate() {
        row_line(
            inner,
            2 + u16::try_from(i).unwrap_or(0),
            false,
            vec![Span::styled(format!("            {part}"), muted)],
            None,
            frame,
            hits,
            theme,
        );
    }
    // Items and the selected item's captures.
    let half = inner.width / 2;
    row_line(
        inner,
        3 + extra,
        false,
        vec![
            Span::styled(
                format!("{:<w$}", "Items", w = usize::from(half.saturating_sub(2))),
                muted,
            ),
            Span::styled("Captures", muted),
        ],
        None,
        frame,
        hits,
        theme,
    );
    let caps: Vec<&CaptureDef> = e
        .members
        .get(e.selected)
        .map(|(m, _, _)| m.captures.iter().collect())
        .unwrap_or_default();
    let rows = n.max(caps.len()).max(1);
    for i in 0..rows {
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
            let style = if sel {
                text.add_modifier(Modifier::BOLD)
            } else {
                text
            };
            let r = Rect::new(inner.x, y, half, 1);
            let cue = if sel && focus(EditField::Items) {
                "▸ "
            } else if sel {
                "› "
            } else {
                "  "
            };
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(
                        cue,
                        Style::default()
                            .fg(theme.accent)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(num, muted),
                    Span::styled(t, style),
                    Span::raw(" ".repeat(pad + 1)),
                    Span::styled(
                        if cross { "✗ " } else { "" },
                        Style::default().fg(theme.danger),
                    ),
                    status_span(*status, theme),
                ])),
                r,
            );
            hits.push(r, HitTarget::Button(Box::new(press(DialogPress::Row(i)))));
        } else if n == 0 && i == 0 {
            row_line(
                inner,
                row,
                false,
                vec![Span::styled("no items · Done deletes the group", muted)],
                None,
                frame,
                hits,
                theme,
            );
        }
        if let Some(c) = caps.get(i) {
            let x = inner.x + half;
            let label = format!("{}  {} {}", c.name, c.from.label(), c.expr);
            let room = inner.right().saturating_sub(x).saturating_sub(3);
            let r = Rect::new(x, y, room + 2, 1);
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(ellipsize(&display_text(&label, room), room), text),
                    Span::styled(" ✕", muted),
                ])),
                r,
            );
            hits.push(
                r,
                HitTarget::Button(Box::new(press(DialogPress::DropCapture(i)))),
            );
        }
    }
    let after = 4 + extra + u16::try_from(rows).unwrap_or(1) + 1;
    // The selected item's own cookie switch (the engine's per-step
    // `use_cookie_jar`), under the list. `at once` uses no jar at all
    // (QA-1920), and says so.
    if let Some((m, title, _)) = e.members.get(e.selected) {
        let on = if m.use_cookie_jar { "on" } else { "off" };
        let shared = if e.mode == GroupMode::AtOnce {
            " (no cookie jar at once)"
        } else if e.cookies {
            ""
        } else {
            " (cookies not shared)"
        };
        let style = if focus(EditField::ItemCookies) {
            text.add_modifier(Modifier::UNDERLINED)
        } else {
            text
        };
        row_line(
            inner,
            after - 1,
            focus(EditField::ItemCookies),
            vec![
                Span::styled(
                    ellipsize(&format!("Cookies for {}  ", display_text(title, 24)), 40),
                    muted,
                ),
                Span::styled(on, style),
                Span::styled(shared, muted),
            ],
            Some(press(DialogPress::Button(DialogButton::ToggleItemCookies))),
            frame,
            hits,
            theme,
        );
    }
    let mut row = after;
    if let Some(c) = &e.capture {
        render_capture(c, inner, row, frame, hits, theme);
        row += 5;
    }
    let add_focus = focus(EditField::AddCapture).then_some(0);
    button_row(
        inner,
        row,
        2,
        hint,
        &[("+ Capture", DialogButton::AddCapture)],
        add_focus,
        9,
        frame,
        hits,
        theme,
    );
    // Why the mode cannot cast these items (`danger`, QA-1920) wins the
    // row over the mixed-hosts note (`warn`).
    let line = match (problem, &e.note) {
        (Some((_, why)), _) => Some((why.clone(), theme.danger)),
        (None, Some(note)) => Some((note.clone(), theme.warn)),
        (None, None) => None,
    };
    if let Some((line, fg)) = line {
        let room = inner.width.saturating_sub(2);
        row_line(
            inner,
            row + 1,
            false,
            vec![Span::styled(
                ellipsize(&line, room),
                Style::default().fg(fg),
            )],
            None,
            frame,
            hits,
            theme,
        );
    }
    // `[ Done ]` (the default) and `[ Cancel ]`; on the row under them, the
    // two that take items out (`[ Delete group ]` asks first, Cancel
    // default), so Delete is never beside the default.
    let focused = |f: EditField| (!cap_open && e.focus == f).then_some(());
    let bottom = (row + 2).min(inner.height.saturating_sub(2));
    button_row(
        inner,
        bottom,
        2,
        "",
        &[
            ("Done", DialogButton::Done),
            ("Cancel", DialogButton::Cancel),
        ],
        focused(EditField::Done)
            .map(|()| 0)
            .or(focused(EditField::Cancel).map(|()| 1)),
        0,
        frame,
        hits,
        theme,
    );
    button_row(
        inner,
        bottom + 1,
        2,
        "",
        &[
            ("Remove this item", DialogButton::RemoveItem),
            ("Delete group", DialogButton::DeleteGroup),
        ],
        focused(EditField::Remove)
            .map(|()| 0)
            .or(focused(EditField::Delete).map(|()| 1)),
        usize::MAX,
        frame,
        hits,
        theme,
    );
}

fn render_capture(
    c: &CaptureForm,
    inner: Rect,
    row: u16,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let muted = theme.muted();
    let text = Style::default().fg(theme.text);
    row_line(
        inner,
        row,
        c.focus == 0,
        vec![Span::styled("  Name      ", muted)],
        Some(press(DialogPress::Field(0))),
        frame,
        hits,
        theme,
    );
    input_field(
        &c.name,
        c.focus == 0,
        inner.x + 14,
        inner.y + row,
        24,
        frame,
        theme,
    );
    row_line(
        inner,
        row + 1,
        c.focus == 1,
        vec![
            Span::styled("  Where     ", muted),
            Span::styled(format!("{} ▾", c.from.label()), text),
        ],
        Some(press(DialogPress::Button(DialogButton::CycleWhere))),
        frame,
        hits,
        theme,
    );
    row_line(
        inner,
        row + 2,
        c.focus == 2,
        vec![Span::styled("  Expr      ", muted)],
        Some(press(DialogPress::Field(2))),
        frame,
        hits,
        theme,
    );
    input_field(
        &c.expr,
        c.focus == 2,
        inner.x + 14,
        inner.y + row + 2,
        inner.width.saturating_sub(16),
        frame,
        theme,
    );
    if let Some(err) = &c.error {
        row_line(
            inner,
            row + 3,
            false,
            vec![Span::styled(
                format!("  {err}"),
                Style::default().fg(theme.danger),
            )],
            None,
            frame,
            hits,
            theme,
        );
    }
    let focus = match c.focus {
        3 => Some(0),
        4 => Some(1),
        _ => None,
    };
    button_row(
        inner,
        row + 4,
        2,
        "",
        &[
            ("Add capture", DialogButton::SaveCapture),
            ("Cancel", DialogButton::CancelCapture),
        ],
        focus,
        0,
        frame,
        hits,
        theme,
    );
}
