//! The Map's **hosts page** on the left bar (MAP-E2, `docs/ux/map.md`
//! §31; bar slots, `docs/arch/semantic-tree.md` §8.2):
//!
//! ```text
//!  ← Places           Map hosts     back to the places
//!  8 hosts · 1 in scope             what is listed
//!
//!  [x] http(s)                  6   the kinds of service: a checklist
//!  [x] smb                      2   (only while there is more than one)
//!
//! ▸○ shop.localhost            35   the hosts, each with its scope mark
//!  ● auth.localhost             8   and its requests
//!
//!   Scope rules               4 ›   the Map's other views, at the bottom
//!   Credentials               – ›
//! ```
//!
//! While the page is drawn the Map's rows pane lists the shown host only
//! ([`Surface::set_host_only`](super::surface::Surface::set_host_only)):
//! its services, an http(s) service's paths nested under it. One cursor
//! serves both: a host selected on the page is the Map's selected row, so
//! every verb (include, exclude, run, show in Traffic) acts on it as it
//! did in the tree.
//!
//! The page is not drawn under 100 columns, while the left bar is hidden
//! and after `← Places`; the hosts are then the top level of the Map's
//! rows, as before.
//!
//! Every control is a node of the left bar's tree ([`entry`]) and its
//! press is that node's action; the drawing ([`item`]) reads the nodes.

use hexe_core::tree::{
    ActionKind, ActionName, BarEdge, Count, NodeId, NodeKey, NodeSpec, NodeState, Role, SlotPos,
    TreeText,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget as _;

use super::actions::TargetCmd;
use super::kinds::Kind;
use super::surface::{Mark, Row, RowKind};
use super::{Target, TargetApi, SURF_TREE};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::shell::bars::{def, EntryDef};
use crate::tools::proxy::columns;
use crate::tools::{RenderCx, ToolCx, ToolId};
use crate::tree::{Node, Tree};
use crate::ui::roles::bar::{BarItem, Form, Size};
use crate::ui::roles::{Actions, Part};

/// The page's entries on the left bar, top to bottom: `← Places`.
pub(crate) const BACK: &str = "map-back";
/// The count line, the kind checklist and the host list (one entry: the
/// bar puts a blank row between entries, and these read as one block).
pub(crate) const HOSTS: &str = "map-hosts";
/// The Map's other views (Scope rules, Credentials), at the bar's bottom.
pub(crate) const VIEWS: &str = "map-views";

/// The page's entries.
pub(crate) const ENTRIES: [EntryDef; 3] = [
    def(BACK, BarEdge::Left, SlotPos::Start, 10),
    def(HOSTS, BarEdge::Left, SlotPos::Mid, 10),
    def(VIEWS, BarEdge::Left, SlotPos::End, 5),
];

/// Cells the page asks of the left bar from 150 columns (the shell clamps
/// it to a third of the terminal).
pub(crate) const WIDTH_WIDE: u16 = 31;
/// Cells it asks under 150 columns.
pub(crate) const WIDTH: u16 = 24;
/// The layout note the host list records: its rows' area.
pub(crate) const NOTE: usize = 23;
/// Most host rows a tree lists (the window the page shows is far smaller).
const MAX_HOSTS: usize = 200;
/// The most rows a Map may have for the shown host to open by itself.
pub(super) const AUTO_OPEN_ROWS: usize = 5_000;

/// The hosts page's state.
#[derive(Debug, Default)]
pub struct Page {
    /// `← Places` was pressed: the left bar shows the places until
    /// `map.hosts` (or the Map is left and shown again).
    pub places: bool,
    /// The keys walk the hosts (Tab reached the page, `shell.rail_focus`).
    /// A host selected on the page has them too.
    pub keys: bool,
    /// The page was drawn on the left bar in the last frame.
    pub on_rail: bool,
    /// Host rows the page had in the last frame.
    pub rows: u16,
}

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

impl Target {
    /// True when the Map offers its hosts page: the surface view with at
    /// least one host, not after `← Places`.
    pub(super) fn page_offered(&self) -> bool {
        self.surface_on() && !self.page.places && self.surface.host_count() > 0
    }

    /// True while the keys walk the page's hosts: the page is drawn, the
    /// rows pane has the focus, and the keys went to the page (Tab, a
    /// click on a host, `target.collapse` from a service row,
    /// `shell.rail_focus`). A host that is merely the selected row (the
    /// Map just opened) leaves the keys with the rows: the first
    /// `nav.down` goes into them.
    pub(super) fn keys_on_page(&self) -> bool {
        self.surface.host_only()
            && !self.card.exchange
            && self.surface_panes.focus() == SURF_TREE
            && self.page.keys
    }

    /// After every state change: keeps the shown host open (its rows are
    /// what the rows pane lists) and the page's key flag honest.
    pub(super) fn page_sync(&mut self, api: Option<&dyn TargetApi>, cx: Option<&mut ToolCx>) {
        if !self.surface.host_only() {
            self.page.keys = false;
            return;
        }
        if self.surface_panes.focus() != SURF_TREE {
            self.page.keys = false;
        }
        // The rows pane lists a host's rows: one is always shown.
        if self.surface.selected().is_none() {
            if let Some(first) = self.surface.tops().first().copied() {
                self.surface.select(first);
                self.sync_pins();
            }
        }
        // A small map opens the shown host by itself; a large one waits
        // for `target.expand` or a click (a build per host walked would
        // not keep up).
        if self.surface.rows().len() <= AUTO_OPEN_ROWS
            && self.shown_host_closed()
            && self.surface.expand_top()
        {
            self.surface_rebuild(api, cx);
        }
    }

    /// True when the shown host has rows it does not list (it is folded).
    pub(super) fn shown_host_closed(&self) -> bool {
        self.surface.shown_top().is_some_and(|top| {
            self.surface.rows().get(top).is_some_and(|r| {
                matches!(r.kind, RowKind::Host(_)) && r.has_children && !r.expanded
            })
        })
    }

    /// The page's and the chips' commands; false: not one of them.
    pub(super) fn page_command(
        &mut self,
        cmd: TargetCmd,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        match cmd {
            TargetCmd::MapPlaces => {
                self.page.places = true;
                self.page.keys = false;
            }
            TargetCmd::MapHosts => {
                self.page.places = false;
                self.page.keys = true;
                self.surface_panes.set_focus(SURF_TREE);
            }
            TargetCmd::MapKind(kind) => {
                self.tree.filter.kinds_off ^= kind.bit();
                self.surface_rebuild(api, Some(cx));
            }
            TargetCmd::MapSeen(seen) => {
                self.tree.filter.seen = seen;
                self.surface_rebuild(api, Some(cx));
            }
            TargetCmd::MapHostsScroll(down) => {
                let rows = usize::from(self.page.rows);
                self.surface.scroll_tops(if down { 1 } else { -1 }, rows);
            }
            TargetCmd::MapInsertionPoints => self.insertion_points(cx),
            _ => return false,
        }
        true
    }

    /// `map.insertion_points`: the newest request of the selected path (the
    /// one the card previews, when it shows one) opens in Recast with its
    /// insertion points revealed. Nothing is sent (rule 9).
    fn insertion_points(&mut self, cx: &mut ToolCx) {
        let Some(id) = self.points_request() else {
            cx.toast(
                "Select a path with a request first",
                crate::toast::ToastLevel::Info,
            );
            return;
        };
        cx.request(crate::tools::AppRequest::Run(Box::new(Action::Pivot(
            Box::new(hexe_core::graph::PivotAction::RevealInsertion(id)),
        ))));
    }

    /// The request `map.insertion_points` acts on.
    pub(super) fn points_request(&self) -> Option<hexe_core::history::HistoryId> {
        let row = self.surface.selected_row()?;
        if !matches!(row.kind, RowKind::Path { .. }) || row.req.is_none() {
            return None;
        }
        self.card
            .subject()
            .filter(|_| self.card.current())
            .or_else(|| self.path_newest(row))
    }

    /// The page's keys (the arrows walk the hosts, `Enter` and `→` go
    /// into the shown host's rows); false: not the page's.
    pub(super) fn page_keys(
        &mut self,
        action: &Action,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        if !self.keys_on_page() {
            return false;
        }
        let page = i64::from(self.page.rows.max(1));
        match action {
            Action::ScrollUp => self.surface.move_tops(-1),
            Action::ScrollDown => self.surface.move_tops(1),
            Action::PageUp => self.surface.move_tops(-page),
            Action::PageDown => self.surface.move_tops(page),
            Action::ScrollTop => self.surface.move_tops(i64::MIN / 2),
            Action::ScrollBottom => self.surface.move_tops(i64::MAX / 2),
            Action::Confirm | Action::Target(TargetCmd::Expand | TargetCmd::ServicesExpand) => {
                // A group header folds; a host's rows take the keys.
                let header = self
                    .surface
                    .selected_row()
                    .is_some_and(|r| matches!(r.kind, RowKind::Group(_)));
                if header {
                    return false;
                }
                if self.shown_host_closed() {
                    // A folded host opens first (a large map).
                    if self.surface.expand_top() {
                        self.surface_rebuild(api, Some(cx));
                    }
                } else {
                    self.page_into_rows();
                    self.sync_pins();
                    return true;
                }
            }
            // Nothing to fold on the page: the shown host stays open.
            Action::Target(TargetCmd::Collapse | TargetCmd::ServicesCollapse)
                if self
                    .surface
                    .selected_row()
                    .is_none_or(|r| !matches!(r.kind, RowKind::Group(_))) =>
            {
                // From a row of the host: its host, on the page.
                if !self.surface.on_page() {
                    if let Some(top) = self.surface.shown_top() {
                        self.surface.select(top);
                    }
                }
            }
            _ => return false,
        }
        self.page.keys = true;
        self.sync_pins();
        self.page_sync(api, Some(cx));
        true
    }

    /// Tab with the page drawn: page → rows → preview → card → page.
    /// True when the step was to or from the page.
    pub(super) fn page_tab(&mut self, forward: bool) -> bool {
        let on_page = self.keys_on_page();
        let focus = self.surface_panes.focus();
        let last = if self.card_shown() {
            super::SURF_CARD
        } else {
            SURF_TREE
        };
        match (on_page, forward) {
            // From the page forward: its rows.
            (true, true) => self.page_into_rows(),
            // From the page back: the last stop.
            (true, false) => {
                self.page.keys = false;
                self.surface_panes.set_focus(last);
            }
            // Onto the page: back from the rows, forward from the last stop.
            (false, false) if focus == SURF_TREE => self.page.keys = true,
            (false, true) if focus == last => {
                self.surface_panes.set_focus(SURF_TREE);
                self.page.keys = true;
            }
            _ => return false,
        }
        true
    }

    /// From the page into the shown host's rows: its first row, unless a
    /// row of it is selected already.
    pub(super) fn page_into_rows(&mut self) {
        self.page.keys = false;
        if self.surface.on_page() {
            let (lo, hi) = self.surface.bounds();
            if hi > lo {
                self.surface.select(lo);
            }
        }
    }

    /// `target.collapse` with the hosts on the page, before the rows'
    /// own: on the shown host there is nothing to fold (it stays open) and
    /// the keys go to the page; true when that was all.
    pub(super) fn page_collapse(&mut self) -> bool {
        if !self.surface.host_only() || self.keys_on_page() {
            return false;
        }
        let host = self
            .surface
            .selected_row()
            .is_some_and(|r| matches!(r.kind, RowKind::Host(_)));
        if host {
            self.page.keys = true;
        }
        host
    }
}

// ---- the tree ---------------------------------------------------------------

/// A row's node key (the Map tree's and the page's): a hash of its host,
/// port, path and method; a cap row by its place.
pub(super) fn row_key(row: &Row, i: usize) -> NodeKey {
    match &row.key {
        Some(k) => NodeKey::Slot(
            format!(
                "row-{:016x}",
                super::nodes::fnv(
                    format!(
                        "{}\u{0}{:?}\u{0}{:?}\u{0}{:?}",
                        k.host, k.port, k.path, k.method
                    )
                    .as_bytes()
                )
            )
            .into(),
        ),
        None => NodeKey::Slot(format!("more-{i}").into()),
    }
}

/// The scope word of a mark, for a node's description.
fn scope_word(row: &Row) -> Option<&'static str> {
    row.scope.map(Mark::word)
}

/// `8 hosts · 1 in scope`, `5 of 8 hosts`.
fn count_text(t: &Target) -> String {
    let s = &t.surface;
    let total = s.host_count();
    let hidden = s.hidden_hosts();
    let hosts = if hidden > 0 {
        format!("{} of {total} hosts", total.saturating_sub(hidden))
    } else if total == 1 {
        "1 host".to_owned()
    } else {
        format!("{total} hosts")
    };
    let in_scope = s
        .tops()
        .iter()
        .take(MAX_HOSTS * 10)
        .filter_map(|i| s.rows().get(*i))
        .filter(|r| r.scope == Some(Mark::In))
        .count();
    if t.scope().is_empty() {
        hosts
    } else {
        format!("{hosts} · {in_scope} in scope")
    }
}

/// The kinds the checklist lists: those a service has, and `other` only
/// beside another one. Empty while there is one kind at most.
pub(super) fn kinds_listed(t: &Target) -> Vec<(Kind, u32)> {
    let counts = t.surface.kind_counts();
    let listed: Vec<(Kind, u32)> = Kind::ALL
        .iter()
        .filter_map(|k| {
            let n = counts.get(k.index()).copied().unwrap_or(0);
            (n > 0).then_some((*k, n))
        })
        .collect();
    if listed.len() > 1 || t.tree.filter.kinds_off != 0 {
        listed
    } else {
        Vec::new()
    }
}

/// The left bar's entry `id` as a node (keyed `id`), its actions resolved
/// into `resolve`. Focus is logic here (the keys' place); the drawing
/// reads the frame's `show_focus`.
pub(crate) fn entry(
    t: &Target,
    id: &str,
    at: NodeId,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> Option<NodeSpec> {
    let mut act =
        |id: NodeId, action: Action, kind: ActionKind| super::nodes::act(resolve, id, action, kind);
    match id {
        BACK => Some(
            NodeSpec::new(slot(BACK), Role::Button, TreeText::hexe("Places")).action(act(
                at,
                Action::Target(TargetCmd::MapPlaces),
                ActionKind::Primary,
            )),
        ),
        VIEWS => {
            let rules = t.scope().include.iter().filter(|r| r.enabled).count()
                + t.scope().exclude.iter().filter(|r| r.enabled).count();
            let creds = if t.creds.unavailable() {
                "–".to_owned()
            } else {
                t.creds.refs.len().to_string()
            };
            let mut group = NodeSpec::new(slot(VIEWS), Role::Group, TreeText::hexe("Map views"));
            for (key, label, value, cmd) in [
                (
                    "scope",
                    "Scope rules",
                    rules.to_string(),
                    TargetCmd::ShowScope,
                ),
                ("creds", "Credentials", creds, TargetCmd::ShowCredentials),
            ] {
                let nid = at.child(&slot(key));
                group = group.child(
                    NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label))
                        .value(TreeText::hexe(value))
                        .action(act(nid, Action::Target(cmd), ActionKind::Primary)),
                );
            }
            Some(group)
        }
        HOSTS => {
            let s = &t.surface;
            let mut region = NodeSpec::new(slot(HOSTS), Role::Region, TreeText::hexe("Map hosts"))
                .context(hexe_core::tree::ContextName::new(Context::Target.name()))
                .child(
                    NodeSpec::new(slot("count"), Role::Status, TreeText::hexe("Hosts"))
                        .value(TreeText::hexe(count_text(t))),
                );
            let kinds = kinds_listed(t);
            if !kinds.is_empty() {
                let gid = at.child(&slot("kinds"));
                let mut group =
                    NodeSpec::new(slot("kinds"), Role::Group, TreeText::hexe("Service kinds"));
                for (kind, n) in kinds {
                    let nid = gid.child(&slot(kind.key()));
                    let on = t.tree.filter.kind_on(kind);
                    group = group.child(
                        NodeSpec::new(
                            slot(kind.key()),
                            Role::CheckBox,
                            TreeText::hexe(kind.label()),
                        )
                        .value(TreeText::hexe(if on { "on" } else { "off" }))
                        .description(TreeText::hexe(format!(
                            "{n} service{}",
                            if n == 1 { "" } else { "s" }
                        )))
                        .action(act(
                            nid,
                            Action::Target(TargetCmd::MapKind(kind)),
                            ActionKind::Primary,
                        )),
                    );
                }
                region = region.child(group);
            }
            // The list, nested so its contexts read from it up are the
            // rows pane's chain: the same keys act on a host here.
            let chain = [Context::Services, Context::Sitemap, Context::List];
            let mut lid = at;
            for c in chain {
                lid = lid.child(&NodeKey::Slot(c.name().into()));
            }
            let lid = lid.child(&slot("hosts"));
            let tops = s.tops();
            let rows = usize::from(t.page.rows.max(1));
            let first = s.tops_window(rows);
            let keys = t.keys_on_page() && t.modal.is_none() && t.filter.is_none();
            let mut list = NodeSpec::new(slot("hosts"), Role::List, TreeText::hexe("Hosts"))
                .context(hexe_core::tree::ContextName::new(Context::MapTree.name()))
                .count(Count {
                    total: tops.len() as u64,
                    first_shown: first as u64,
                });
            for down in [true, false] {
                list = list.action(act(
                    lid,
                    Action::Target(TargetCmd::MapHostsScroll(down)),
                    ActionKind::Navigation,
                ));
            }
            let shown = s.shown_top();
            let mut row_focused = false;
            // The shown window, and the shown host wherever it is.
            let window = first
                ..first
                    .saturating_add(rows.max(MAX_HOSTS / 4))
                    .min(tops.len());
            for (k, i) in tops.iter().enumerate() {
                if !window.contains(&k) && shown != Some(*i) {
                    continue;
                }
                let Some(row) = s.rows().get(*i) else {
                    continue;
                };
                let key = row_key(row, *i);
                let nid = lid.child(&key);
                let mut state = NodeState::EMPTY;
                let item = match row.kind {
                    RowKind::Group(_) => {
                        state |= if row.expanded {
                            NodeState::EXPANDED
                        } else {
                            NodeState::COLLAPSED
                        };
                        NodeSpec::new(key, Role::ListItem, TreeText::hexe(row.label.clone()))
                            .value(TreeText::hexe(row.detail.clone()))
                    }
                    _ => {
                        let mut n =
                            NodeSpec::new(key, Role::ListItem, TreeText::target(row.label.clone()));
                        if let Some(req) = row.req {
                            n = n.value(TreeText::hexe(format!(
                                "{} request{}",
                                hexe_core::surface::req_text(req),
                                if req == 1 { "" } else { "s" }
                            )));
                        }
                        if let Some(word) = scope_word(row) {
                            n = n.description(TreeText::hexe(word));
                        }
                        n
                    }
                };
                if shown == Some(*i) {
                    state |= NodeState::SELECTED;
                    if keys {
                        state |= NodeState::FOCUSABLE | NodeState::FOCUSED;
                        row_focused = true;
                    }
                }
                let row_no = u64::try_from(*i).unwrap_or(u64::MAX);
                list = list.child(item.state(state).action(act(
                    nid,
                    Action::Target(TargetCmd::MapSelectRow(row_no)),
                    ActionKind::Primary,
                )));
            }
            let mut ls = NodeState::FOCUSABLE;
            if keys && !row_focused {
                ls |= NodeState::FOCUSED;
            }
            let mut node = list.state(ls);
            for c in chain.iter().rev() {
                node = NodeSpec::new(
                    NodeKey::Slot(c.name().into()),
                    Role::Group,
                    TreeText::hexe("Hosts"),
                )
                .context(hexe_core::tree::ContextName::new(c.name()))
                .child(node);
            }
            Some(region.child(node))
        }
        _ => None,
    }
}

/// The id of the host list under the entry's node.
fn list_id(entry: NodeId) -> NodeId {
    let mut id = entry;
    for c in [Context::Services, Context::Sitemap, Context::List] {
        id = id.child(&NodeKey::Slot(c.name().into()));
    }
    id.child(&slot("hosts"))
}

// ---- drawing ----------------------------------------------------------------

/// Records `rect` as node `n` with its press (its gesture).
fn place(hits: &mut HitMap, n: &Node, actions: Actions<'_>, rect: Rect) {
    let gesture = crate::dispatch::gesture(n, actions, false);
    hits.place_node(rect, n.id, Part::Body, gesture);
}

/// `text` in `width` cells with `right` flush right (cut on the left
/// part first, never the right one).
fn two_ends(left: Vec<Span<'static>>, right: Span<'static>, width: u16) -> Line<'static> {
    let rw = right.width();
    let room = usize::from(width).saturating_sub(rw + 1);
    let mut used = 0usize;
    let mut spans = Vec::with_capacity(left.len() + 2);
    for sp in left {
        let left_room = room.saturating_sub(used);
        if left_room == 0 {
            break;
        }
        let text = columns::fit(&sp.content, u16::try_from(left_room).unwrap_or(u16::MAX));
        used += columns::cells(&text);
        spans.push(Span::styled(text, sp.style));
    }
    let pad = usize::from(width).saturating_sub(used + rw);
    let base = right
        .style
        .bg
        .map_or(Style::default(), |bg| Style::default().bg(bg));
    spans.push(Span::styled(" ".repeat(pad), base));
    spans.push(right);
    Line::from(spans)
}

/// How the left bar's entry `id` draws, from its `node` of the bar's tree.
pub(crate) fn item<'a>(
    t: &'a Target,
    id: &str,
    node: &'a Node,
    view: &'a crate::dispatch::View,
    cx: &'a RenderCx<'a>,
) -> Option<BarItem<'a>> {
    let form = match id {
        BACK => Form::draw(Size::Rows(1), 0, move |rect, buf, hits| {
            let theme = cx.theme;
            let line = two_ends(
                vec![
                    Span::styled(" ← ", theme.accented()),
                    Span::styled("Places", Style::default().fg(theme.text)),
                ],
                Span::styled(
                    "Map hosts ",
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                ),
                rect.width,
            );
            line.render(rect, buf);
            // The press is on `← Places`, not on the page's title.
            let back = Rect {
                width: rect.width.min(10),
                ..rect
            };
            place(hits, node, view.actions(), back);
        }),
        VIEWS => Form::draw(Size::Rows(2), 0, move |rect, buf, hits| {
            let theme = cx.theme;
            for (k, n) in view.tree().children(node).iter().enumerate() {
                let Ok(k) = u16::try_from(k) else { break };
                if k >= rect.height {
                    break;
                }
                let row = Rect {
                    y: rect.y + k,
                    height: 1,
                    ..rect
                };
                let value = n.value.as_ref().map_or("", |v| v.text.as_str());
                let value = if value == "0" { "" } else { value };
                two_ends(
                    vec![
                        Span::raw("  "),
                        Span::styled(n.label.text.clone(), Style::default().fg(theme.text)),
                    ],
                    Span::styled(format!("{value} › "), theme.muted()),
                    rect.width,
                )
                .render(row, buf);
                place(hits, n, view.actions(), row);
            }
        }),
        HOSTS => Form::draw(Size::Fill { min: 4 }, 0, move |rect, buf, hits| {
            draw_hosts(t, node, view.tree(), view.actions(), rect, buf, hits, cx);
        }),
        _ => return None,
    };
    Some(BarItem {
        id: node.id,
        forms: vec![form],
    })
}

/// The hosts entry: the count line, the kind checklist, the host list in
/// the rows left.
#[allow(clippy::too_many_arguments)] // tree, table, buffer, hit map
fn draw_hosts(
    t: &Target,
    entry: &Node,
    tree: &Tree,
    actions: Actions<'_>,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if area.is_empty() {
        return;
    }
    let theme = cx.theme;
    let plain = !theme.glyphs.minimap();
    let kid = |key: &'static str| tree.get(entry.id.child(&slot(key)));
    let row_at = |y: u16| Rect {
        y,
        height: 1,
        ..area
    };
    let mut y = area.y;
    let end = area.bottom();
    if let Some(n) = kid("count") {
        let text = n.value.as_ref().map_or("", |v| v.text.as_str());
        Line::from(vec![
            Span::raw(" "),
            Span::styled(
                columns::fit(text, area.width.saturating_sub(1)),
                theme.muted(),
            ),
        ])
        .render(row_at(y), buf);
        y += 1;
    }
    // The checklist, when the rows left still hold four hosts.
    let kinds: &[Node] = kid("kinds").map(|g| tree.children(g)).unwrap_or_default();
    let kinds_rows = u16::try_from(kinds.len()).unwrap_or(u16::MAX);
    if !kinds.is_empty() && end.saturating_sub(y) >= kinds_rows.saturating_add(6) {
        y += 1;
        for n in kinds {
            let on = n.value.as_ref().is_some_and(|v| v.text == "on");
            let count = n
                .description
                .as_ref()
                .and_then(|d| d.text.split(' ').next())
                .unwrap_or("")
                .to_owned();
            let st = if on {
                Style::default().fg(theme.text)
            } else {
                theme.muted()
            };
            let r = row_at(y);
            two_ends(
                vec![
                    Span::styled(if on { " [x] " } else { " [ ] " }, st),
                    Span::styled(n.label.text.clone(), st),
                ],
                Span::styled(format!("{count} "), theme.muted()),
                area.width,
            )
            .render(r, buf);
            place(hits, n, actions, r);
            y += 1;
        }
    }
    if end.saturating_sub(y) > 3 {
        y += 1;
    }
    let list_rect = Rect {
        y,
        height: end.saturating_sub(y),
        ..area
    };
    hits.note(ToolId::Target.tab(), NOTE, LayoutNote::Area(list_rect));
    let Some(list) = tree.get(list_id(entry.id)) else {
        return;
    };
    hits.place_node(list_rect, list.id, Part::Body, None);
    let nav = actions.all_of_kind(list, ActionKind::Navigation);
    if let [down, up] = nav.as_slice() {
        hits.wheel_node(list.id, (*up).clone(), (*down).clone());
    }
    let s = &t.surface;
    let tops = s.tops();
    let fit = usize::from(list_rect.height);
    let first = s.tops_window(fit);
    let keys = cx.show_focus && t.keys_on_page() && t.modal.is_none();
    let shown = s.shown_top();
    for (k, i) in tops.iter().skip(first).take(fit).enumerate() {
        let Some(row) = s.rows().get(*i) else {
            continue;
        };
        let Ok(k) = u16::try_from(k) else { break };
        let r = row_at(list_rect.y + k);
        let selected = shown == Some(*i);
        host_line(row, selected, keys, plain, r.width, theme).render(r, buf);
        let nid = list.id.child(&row_key(row, *i));
        hits.place_node(
            r,
            nid,
            Part::Body,
            Some(HitTarget::Row {
                tool: ToolId::Target.tab(),
                pane: SURF_TREE,
                row: u64::try_from(*i).unwrap_or(u64::MAX),
            }),
        );
        if s.selected() == Some(*i) {
            hits.name(r, crate::tutorial::anchor::Region::SelectedRow);
        }
    }
    if tops.len() > fit && fit > 0 {
        // More hosts than rows: where the window is, in the last column.
        let total = u64::try_from(tops.len()).unwrap_or(u64::MAX);
        let view = u64::try_from(fit).unwrap_or(u64::MAX);
        let offset = u64::try_from(first).unwrap_or(u64::MAX);
        if let Some(th) = crate::ui::kit::scrollbar::thumb(list_rect.height, total, view, offset) {
            let x = list_rect.right().saturating_sub(1);
            for k in th.pos..th.pos.saturating_add(th.len).min(list_rect.height) {
                if let Some(cell) = buf.cell_mut((x, list_rect.y + k)) {
                    cell.set_symbol(theme.glyphs.glyph(crate::shell::glyphs::Glyph::ScrollThumb));
                    cell.set_style(Style::default().fg(theme.text_muted));
                }
            }
        }
    }
}

/// One host (or group header) of the page, `width` cells wide: the shown
/// one's `▸` (and the selection band while the keys are here), its scope
/// mark, its name, its requests flush right.
fn host_line(
    row: &Row,
    selected: bool,
    keys: bool,
    plain: bool,
    width: u16,
    theme: &crate::theme::Theme,
) -> Line<'static> {
    let band = selected && keys;
    let base = if band {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let tint = |c| theme.tint(base, c, band);
    let muted = tint(if band {
        theme.selection_fg
    } else {
        theme.text_muted
    });
    let marker = if keys {
        tint(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        tint(theme.text_muted)
    };
    let mut left = vec![Span::styled(if selected { "▸" } else { " " }, marker)];
    if let RowKind::Group(_) = row.kind {
        let arrow = match (row.expanded, plain) {
            (true, false) => "▼",
            (false, false) => "▶",
            (true, true) => "v",
            (false, true) => ">",
        };
        left.push(Span::styled(format!("{arrow} "), muted));
        left.push(Span::styled(row.label.clone(), muted));
        let count = row.detail.split(' ').next().unwrap_or("").to_owned();
        return two_ends(left, Span::styled(format!("{count} "), muted), width);
    }
    let mark = row.mark.and_then(|m| m.glyph(plain)).unwrap_or(" ");
    left.push(Span::styled(mark, muted));
    left.push(Span::styled(" ", base));
    let label = if row.muted {
        muted
    } else if selected {
        base.add_modifier(Modifier::BOLD)
    } else {
        base
    };
    left.push(Span::styled(row.label.clone(), label));
    if let Some(w) = row.warn {
        left.push(Span::styled(format!("  {w}"), tint(theme.warn)));
    }
    let req = row
        .req
        .map(hexe_core::surface::req_text)
        .unwrap_or_default();
    two_ends(left, Span::styled(format!("{req} "), muted), width)
}
