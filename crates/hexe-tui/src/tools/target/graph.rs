//! Target › Graph view (M9b, EG5): the classic-shell surface of the entity
//! graph (menu-layout §7.3, `docs/ux/entity-graph.md` P1–P6). It shows a
//! **focused entity** and its typed neighbours grouped by
//! [`GroupKind`], with reverse-enrichment lines on a request, a breadcrumb
//! trail, and drill-in / back navigation.
//!
//! **EG5: it reads the world.** The standing node and the trail hold
//! [`EntityRef`]s; every query goes through the world read API off the UI
//! thread (`EngineHandle::graph().entity_*` → `EngineNotice::Entity`, rule
//! 5): `entity_roots` for the entry hosts and `entity_focus` for a node,
//! whose answer also carries the few card facts the view shows under the
//! breadcrumb (spec P1 `joined by …`, P5 `tags` and `note`) and the
//! per-endpoint params' `+N elsewhere` (P3) for a host, port, endpoint or
//! param ([`FocusFacts`]). The UI thread never takes the world lock.
//!
//! **Live (spec P6).** An `EngineNotice::GraphChanged` whose mask meets the
//! view re-asks the standing query; the answer is parked in a
//! [`LiveList`] and applied at most twice a second, never during a gesture
//! (a mouse button held, a menu or dialog open, a wheel burst), keeping the
//! selected entity at its screen row
//! and placing new rows at their sorted place with a `+` marker and an
//! `N new ↓` badge. While the world is still reading history the facets
//! say `so far` and, after 400 ms, `↻ reading history`. A click resolves
//! against the row ids of the **last drawn frame** (each row's hit carries
//! a stable id, not an index), so an update landing before the click
//! never redirects it.
//!
//! Rendering is a pure function of this state (rule 4): it draws a single
//! scrollable list and records one `HitTarget::Row` per selectable row,
//! per breadcrumb crumb and for the badge.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use hexe_core::graph::view::{
    EntityAnnotation, EntityAnnotationKind, EntityFacets, EntityFact, EntityFocus, EntityNode,
    EntityRef, FocusFacts, GroupKind, Tracked,
};
use hexe_core::graph::world::{HostKey, KeyKind};
use hexe_core::graph::{AnnotationKind, ComponentMask, Count, EdgeKind, NodeId};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::{Target, GRAPH, GRAPH_BADGE, GRAPH_CRUMB, SLOT_GRAPH};
use crate::action::Action;
use crate::engine::graph::EntityReply;
use crate::engine::{EngineNotice, RequestId};
use crate::entity_edit::GraphEditCmd;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::tools::live::{Gesture, GraphNotice, LiveList, LiveRow, RefreshGate, WheelBurst};
use crate::tools::proxy::columns;
use crate::tools::proxy::render::{empty_state, padded};
use crate::tools::tab::TabId;
use crate::tools::{pane_block, RenderCx, ToolCx};
use crate::ui::escape::escaped_text;

/// Which group a row belongs to (`None`: the enrichment block).
type GroupId = Option<GroupKind>;

/// What a row stands on, as its key names it (QA-EG5-1): an entity under
/// the standing node's host by its key **below** that host, so a scan
/// import that merges the traffic host into the scanned one (the host's
/// primary key, and so every child's durable key, changes) keeps the rows;
/// anything else by its ref.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum RowRef {
    /// Under the standing host: the key's kind and its text below the host.
    Here(KeyKind, String),
    /// Anything else.
    Ref(EntityRef),
}

impl RowRef {
    /// `r` relative to the standing host `here`.
    fn of(r: &EntityRef, here: Option<&HostKey>) -> Self {
        if let (Some(here), Some(key)) = (here, r.durable()) {
            if key.root_host() == Some(here) {
                if let Some((kind, below)) = key.below_host() {
                    return Self::Here(kind, below);
                }
            }
        }
        Self::Ref(r.clone())
    }
}

/// A row's stable key across answers: what it shows, plus an occurrence
/// number so two identical rows of one answer still have distinct keys.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum RowKey {
    /// A group header.
    Section(GroupId),
    /// An enrichment line: its kind tag and what it points at.
    Enrich(&'static str, RowRef, u16),
    /// A neighbour in a group.
    Neighbor(GroupKind, RowRef, u16),
    /// An entry host.
    Root(EntityRef, u16),
}

/// What a row shows.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RowKind {
    /// A muted group / section header (`request to (14)`).
    Section(String),
    /// A reverse-enrichment line, standing on the entity it points at.
    Enrich(EntityAnnotation),
    /// A neighbour of a group.
    Neighbor(GroupKind, EntityNode),
    /// An entry host, shown before any node is focused.
    Root(EntityNode),
}

/// A rendered row of the Graph view's single list. Section headers are not
/// selectable; the rest are entities the cursor can stand on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    key: RowKey,
    kind: RowKind,
}

impl LiveRow for Row {
    type Key = RowKey;

    fn key(&self) -> RowKey {
        self.key.clone()
    }
}

impl Row {
    /// The entity this row stands on, if it is a selectable one.
    fn entity(&self) -> Option<&EntityRef> {
        match &self.kind {
            RowKind::Enrich(a) => Some(&a.target),
            RowKind::Neighbor(_, n) | RowKind::Root(n) => Some(&n.entity),
            RowKind::Section(_) => None,
        }
    }

    fn selectable(&self) -> bool {
        self.entity().is_some()
    }
}

/// The few card facts the Graph view shows under its breadcrumb (spec P1
/// `joined by …`, P5 `tags`/`note`) and the per-endpoint params'
/// `+N elsewhere` (P3), from the standing entity's focus answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Facts {
    /// Muted lines (raw text; escaped when drawn), each with the dialog a
    /// click on it opens (EG5b: the `tags` / `note` lines of an editable
    /// entity).
    lines: Vec<(String, Option<EditLine>)>,
    /// Other endpoints carrying a param's name, by the param's ref.
    elsewhere: HashMap<EntityRef, Count>,
    /// Why an edit of the standing entity would be refused now (EG5b
    /// review: the menu's `Edit` rows are disabled with it).
    block: Option<hexe_core::graph::view::EditBlock>,
}

/// What a click on a fact line opens (EG5b).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditLine {
    /// This dialog.
    One(GraphEditCmd),
    /// The merged empty line: `tags` (and the rest of the line) opens the
    /// tags dialog, the word `note` the note's.
    Both,
}

/// The `tags` / `note` line of an editable entity with nothing set (EG5b,
/// spec P5b: the way in).
pub const EMPTY_EDIT_LINE: &str = "none · click to edit";

/// The one line of an editable entity with neither tags nor a note (EG5b
/// review decision (g): the hint shows once).
const BOTH_EMPTY_PREFIX: &str = "tags · ";

/// The merged line's tail in a column too narrow for [`EMPTY_EDIT_LINE`].
const BOTH_EMPTY_SHORT: &str = "click to edit";

impl Facts {
    /// The lines of the focus's card facts.
    fn of(facts: &FocusFacts) -> Self {
        let mut lines = Vec::new();
        let edit = |cmd| facts.editable.then_some(EditLine::One(cmd));
        let mut tags_seen = false;
        let mut note_seen = false;
        for fact in &facts.facts {
            match fact {
                EntityFact::Joined {
                    name,
                    source,
                    claimed,
                    kinds,
                } => {
                    let claim = if *claimed { " · claimed" } else { "" };
                    lines.push((
                        format!(
                            "joined by name {name} ({source}{claim}): {}",
                            kinds.join(" + ")
                        ),
                        None,
                    ));
                }
                EntityFact::Tags(tags) if !tags.is_empty() => {
                    tags_seen = true;
                    let tags: Vec<String> = tags.iter().map(|(t, _)| format!("#{t}")).collect();
                    lines.push((
                        format!("tags  {}", tags.join(" ")),
                        edit(GraphEditCmd::TagAdd),
                    ));
                }
                EntityFact::Note { text, bytes } if *bytes > 0 => {
                    note_seen = true;
                    let first = text.lines().next().unwrap_or_default();
                    let more = first.len() < *bytes;
                    lines.push((
                        format!("note  {first}{}", if more { "…" } else { "" }),
                        edit(GraphEditCmd::NoteEdit),
                    ));
                }
                _ => {}
            }
        }
        // QA-EG5b-1/3: a part an edit is refused for says why, on its own
        // line or after its value (a click still toasts the whole reason).
        use hexe_core::graph::view::EditPart;
        let why = |part| facts.edit_block.and_then(|b| b.blocks(part));
        let (tags_why, note_why) = (why(EditPart::Tags), why(EditPart::Note));
        if facts.editable && (tags_why.is_some() || note_why.is_some()) {
            for (label, seen, why, cmd) in [
                ("tags", tags_seen, tags_why, GraphEditCmd::TagAdd),
                ("note", note_seen, note_why, GraphEditCmd::NoteEdit),
            ] {
                let Some(why) = why else {
                    if !seen {
                        lines.push((format!("{label}  {EMPTY_EDIT_LINE}"), edit(cmd)));
                    }
                    continue;
                };
                match lines
                    .iter_mut()
                    .find(|(l, c)| *c == edit(cmd) && l.starts_with(label))
                {
                    Some((l, _)) => {
                        l.push_str(" · ");
                        l.push_str(why);
                    }
                    None => lines.push((format!("{label}  {why}"), edit(cmd))),
                }
            }
        } else if facts.editable && !tags_seen && !note_seen {
            // EG5b: an editable entity always offers both, on one line
            // when neither is set (review decision (g): the hint shows
            // once).
            lines.push((
                format!("{BOTH_EMPTY_PREFIX}note  {EMPTY_EDIT_LINE}"),
                Some(EditLine::Both),
            ));
        } else if facts.editable && !tags_seen {
            lines.push((
                format!("tags  {EMPTY_EDIT_LINE}"),
                edit(GraphEditCmd::TagAdd),
            ));
        } else if facts.editable && !note_seen {
            lines.push((
                format!("note  {EMPTY_EDIT_LINE}"),
                edit(GraphEditCmd::NoteEdit),
            ));
        }
        let elsewhere = facts.elsewhere.iter().cloned().collect();
        Self {
            lines,
            elsewhere,
            block: facts.edit_block,
        }
    }
}

/// How long a held refresh waits before the view looks again (a dialog is
/// open: the app does not tell a tool when it closes).
const HOLD_POLL: Duration = Duration::from_millis(100);

/// The entity-graph view's state (M9b, EG5): the focused path, the last
/// answer and the live list.
#[derive(Debug)]
pub struct GraphView {
    /// The focused path, newest last (`trail.last()` is the standing node).
    /// Empty = showing the entry-host list.
    trail: Vec<EntityNode>,
    /// Nodes popped by Back, for Forward.
    forward: Vec<EntityNode>,
    /// The standing node's view / neighbours / enrichment / facets, once
    /// the answer arrives (`None` while in flight).
    focus: Option<Box<EntityFocus>>,
    /// The standing node's card facts (`None` until its focus lands, and
    /// for a kind with no card).
    facts: Option<Facts>,
    /// A live focus answer parked with its rows in [`Self::list`]: its
    /// facets, facts and label are shown when the rows are (QA-EG5-2).
    parked: Option<Box<EntityFocus>>,
    /// Entry nodes (hosts), shown while nothing is focused.
    roots: Vec<EntityNode>,
    /// The rows on screen, their selection, scroll and new-row marks.
    list: LiveList<Row>,
    /// Stable hit ids of the rows (a click names the row it saw).
    uids: HashMap<RowKey, u64>,
    /// The reverse of [`Self::uids`].
    by_uid: HashMap<u64, RowKey>,
    /// The next hit id (never reused).
    next_uid: u64,
    /// The in-flight focus / roots request, to match its reply.
    req: Option<RequestId>,
    /// Whether [`Self::req`] is a live re-ask (its answer is merged).
    req_live: bool,
    /// The last error, worded for display.
    error: Option<String>,
    /// Saved `(selected row, scroll)` per depth so Back/Forward restore the
    /// row we drilled from (QA-1265): key `0` is the roots list, `i + 1` is
    /// `trail[i]`.
    saved: HashMap<usize, (Option<RowKey>, usize)>,
    /// A `(selected row, scroll)` to re-apply once the next answer lands.
    pending_select: Option<(Option<RowKey>, usize)>,
    /// When a graph-changed notice calls for a re-ask, and the hint.
    gate: RefreshGate,
    /// The wheel burst that holds updates.
    wheel: WheelBurst,
    /// The last time the view was told (ticks, notices, wheel).
    clock: Option<Instant>,
    /// The last tick held an answer for a gesture.
    held: bool,
    /// `↻ reading history` shows.
    hint: bool,
    /// A refresh was due while hidden or while a request was in flight.
    stale: bool,
    /// The last answer said the world was still building.
    building: bool,
    /// The list area's height, as the last frame drew it.
    view_rows: u16,
}

impl Default for GraphView {
    fn default() -> Self {
        // A first guess at the list's height until the first frame says it
        // (a one-row viewport would scroll the first header away).
        let mut list = LiveList::default();
        list.set_viewport(20);
        Self {
            trail: Vec::new(),
            forward: Vec::new(),
            focus: None,
            facts: None,
            parked: None,
            roots: Vec::new(),
            list,
            uids: HashMap::new(),
            by_uid: HashMap::new(),
            next_uid: 0,
            req: None,
            req_live: false,
            error: None,
            saved: HashMap::new(),
            pending_select: None,
            // The view shows every kind of graph data (hosts, ports,
            // endpoints, params, findings, canary, tags): any change counts.
            gate: RefreshGate::new(ComponentMask::everything()),
            wheel: WheelBurst::default(),
            clock: None,
            held: false,
            hint: false,
            stale: false,
            building: false,
            view_rows: 0,
        }
    }
}

/// How many rows PageUp / PageDown jump by in the Graph list.
const PAGE: isize = 10;

impl GraphView {
    /// The entity the trail stands on.
    pub fn focused_ref(&self) -> Option<&EntityRef> {
        self.trail.last().map(|n| &n.entity)
    }

    /// What the pivot popup should pivot from (QA-1260): the highlighted
    /// row's entity as the world named it (a method endpoint, a param of
    /// one endpoint, a plugin's entity), falling back to the standing one
    /// when the cursor is not on a selectable row.
    pub fn selected_ref(&self) -> Option<EntityRef> {
        self.selected_row()
            .and_then(Row::entity)
            .or_else(|| self.focused_ref())
            .cloned()
    }

    /// The highlighted list row.
    fn selected_row(&self) -> Option<&Row> {
        self.list.selected().and_then(|i| self.list.row(i))
    }

    /// Current depth key for [`Self::saved`] (0 = roots list).
    fn depth(&self) -> usize {
        self.trail.len()
    }

    /// Remembers where the cursor is at the current depth before a navigation.
    fn remember(&mut self) {
        self.saved
            .insert(self.depth(), (self.list.selected_key(), self.list.scroll()));
    }

    /// Queues the saved position for the depth we just moved to, to re-apply
    /// when its answer lands (or now, when the rows are already present).
    fn restore_pending(&mut self) {
        self.pending_select = Some(self.saved.get(&self.depth()).cloned().unwrap_or((None, 0)));
    }

    /// Clears what was shown for the node we leave.
    fn clear_shown(&mut self) {
        self.focus = None;
        self.facts = None;
        self.parked = None;
        self.error = None;
        self.pending_select = None;
        self.list.reset(Vec::new());
        self.sync_uids();
    }

    /// Entered the Graph view: ask for entry hosts, or re-ask for the standing
    /// node's neighbours if they were dropped; a change that came while the
    /// view was hidden is re-read now.
    pub fn show(&mut self, cx: &mut ToolCx) {
        if self.stale && (self.focus.is_some() || !self.roots.is_empty()) {
            self.stale = false;
            self.live_reask(cx);
            return;
        }
        if let Some(node) = self.trail.last() {
            if self.focus.is_none() && self.req.is_none() {
                let r = node.entity.clone();
                self.ask_focus(r, false, cx);
            }
        } else if self.roots.is_empty() && self.req.is_none() {
            self.ask_roots(false, cx);
        }
    }

    fn ask_focus(&mut self, r: EntityRef, live: bool, cx: &mut ToolCx) {
        self.req = cx.engine().map(|e| e.graph().entity_focus(r));
        self.req_live = live;
    }

    fn ask_roots(&mut self, live: bool, cx: &mut ToolCx) {
        self.req = cx.engine().map(|e| e.graph().entity_roots());
        self.req_live = live;
    }

    /// Stands on `id` (a pivot `FocusNode`, or `ShowGraphNode`): pushes it
    /// onto the trail and asks the engine for its neighbours.
    pub fn focus_id(&mut self, id: NodeId, cx: &mut ToolCx) {
        let r = EntityRef::from_node(id);
        let label = stub_label(&r);
        self.focus_node(EntityNode::new(r, label, None), cx);
    }

    /// Stands on `node` (the drill-in target already labelled).
    fn focus_node(&mut self, node: EntityNode, cx: &mut ToolCx) {
        if self.trail.last().is_some_and(|n| n.entity == node.entity) {
            return;
        }
        self.remember();
        self.forward.clear();
        self.trail.push(node.clone());
        self.clear_shown();
        self.ask_focus(node.entity, false, cx);
    }

    /// Re-asks what the standing depth shows (after a move along the trail).
    fn ask_standing(&mut self, cx: &mut ToolCx) {
        match self.trail.last() {
            Some(node) => {
                let r = node.entity.clone();
                self.ask_focus(r, false, cx);
            }
            None if self.roots.is_empty() => self.ask_roots(false, cx),
            None => {
                // The roots are already here: restore the row at once.
                self.req = None;
                let rows = root_rows(&self.roots);
                self.land(rows, false);
            }
        }
    }

    /// Goes back one step in the trail (to the previous node, or the entry
    /// list). Returns whether it moved.
    fn back(&mut self, cx: &mut ToolCx) -> bool {
        if self.trail.is_empty() {
            return false;
        }
        self.remember();
        if let Some(gone) = self.trail.pop() {
            self.forward.push(gone);
        }
        self.clear_shown();
        self.restore_pending();
        self.ask_standing(cx);
        true
    }

    /// Jumps to trail `depth` (0 = the Hosts root list), the way back a
    /// breadcrumb crumb offers (QA-1266). Keeps `depth` trail entries; the
    /// dropped tail becomes the Forward stack (nearest first). Returns whether
    /// it moved (a click on the standing crumb or a deeper one is a no-op).
    pub fn go_to_depth(&mut self, depth: usize, cx: &mut ToolCx) -> bool {
        if depth >= self.trail.len() {
            return false;
        }
        self.remember();
        while self.trail.len() > depth {
            if let Some(n) = self.trail.pop() {
                self.forward.push(n);
            }
        }
        self.clear_shown();
        self.restore_pending();
        self.ask_standing(cx);
        true
    }

    /// Goes forward one step (undoes a Back). Returns whether it moved.
    fn forward(&mut self, cx: &mut ToolCx) -> bool {
        let Some(node) = self.forward.pop() else {
            return false;
        };
        self.remember();
        self.trail.push(node);
        self.clear_shown();
        self.restore_pending();
        self.ask_standing(cx);
        true
    }

    /// A reply of the world read API (EG5). Returns whether it was this
    /// view's (its focus or roots request).
    pub fn on_entity(
        &mut self,
        request: RequestId,
        result: &Result<EntityReply, String>,
        cx: &mut ToolCx,
    ) -> bool {
        self.clock = Some(cx.now());
        if self.req != Some(request) {
            return false;
        }
        self.req = None;
        let live = std::mem::take(&mut self.req_live);
        match result {
            Ok(EntityReply::Focus(focus)) => {
                // Only when it is the node we are standing on.
                if self.focused_ref() == Some(&focus.view.entity) {
                    let rows = focus_rows(focus);
                    if live && !self.list.is_empty() {
                        // QA-EG5-2: the whole answer is parked with its rows
                        // (facets, facts, crumb label), so nothing of the
                        // view moves while a gesture holds the groups.
                        self.parked = Some(focus.clone());
                        self.list.offer(rows);
                    } else {
                        self.parked = None;
                        self.take_focus(focus, live);
                        self.error = None;
                        self.land(rows, live);
                    }
                }
            }
            Ok(EntityReply::Roots { nodes, building }) => {
                if self.trail.is_empty() {
                    self.building = *building;
                    self.roots.clone_from(nodes);
                    self.error = None;
                    let rows = root_rows(&self.roots);
                    self.land(rows, live);
                }
            }
            // The pivot popup and the card consume the other replies.
            Ok(_) => {}
            // A failed live re-ask keeps what is on screen.
            Err(e) if !live => self.error = Some(e.clone()),
            Err(_) => {}
        }
        if std::mem::take(&mut self.stale) {
            self.live_reask(cx);
        }
        true
    }

    /// Shows `focus`'s non-row content: the crumb label, the building
    /// flag, the card facts and the facets. `live`: a live answer whose
    /// card could not be read keeps the facts on screen (the next change
    /// asks again).
    fn take_focus(&mut self, focus: &EntityFocus, live: bool) {
        if let Some(cur) = self.trail.last_mut() {
            cur.label.clone_from(&focus.neighbors.node.label);
            cur.detail.clone_from(&focus.neighbors.node.detail);
        }
        self.building = focus.view.building;
        match &focus.facts {
            Some(f) => self.facts = Some(Facts::of(f)),
            None if !live => self.facts = None,
            None => {}
        }
        self.focus = Some(Box::new(focus.clone()));
    }

    /// An answer's rows: a first answer replaces the list (the queued
    /// selection re-applied); a live one is parked for [`Self::tick`].
    fn land(&mut self, rows: Vec<Row>, live: bool) {
        if live && !self.list.is_empty() {
            self.list.offer(rows);
            return;
        }
        self.list.reset(rows);
        self.sync_uids();
        let (key, scroll) = self.pending_select.take().unwrap_or((None, 0));
        let at = key
            .and_then(|k| self.list.index_of(&k))
            .filter(|i| self.list.row(*i).is_some_and(Row::selectable));
        if let Some(i) = at.or_else(|| self.selectable_rows().first().copied()) {
            self.list.select(i);
        }
        self.list.scroll_to(scroll);
        self.keep_selection_in_view();
    }

    /// A graph-changed notice (spec P6). `visible`: the Graph view is on
    /// screen (else the re-ask waits for [`Self::show`]).
    pub fn on_graph_changed(&mut self, notice: &EngineNotice, visible: bool, cx: &mut ToolCx) {
        let Some(n) = GraphNotice::of(notice) else {
            return;
        };
        let now = cx.now();
        self.clock = Some(now);
        let refresh = self.gate.on_notice(n, now);
        self.hint = self.gate.hint_visible(now);
        if !refresh {
            return;
        }
        if !visible {
            self.stale = true;
            return;
        }
        self.live_reask(cx);
    }

    /// Re-asks the standing query as a live refresh (its answer is merged);
    /// waits for the reply in flight first.
    fn live_reask(&mut self, cx: &mut ToolCx) {
        if self.req.is_some() {
            self.stale = true;
            return;
        }
        match self.trail.last() {
            Some(node) if self.focus.is_some() => {
                let r = node.entity.clone();
                self.ask_focus(r, true, cx);
            }
            Some(_) => {}
            None => self.ask_roots(true, cx),
        }
    }

    /// The view's timer: applies a parked answer when no gesture holds it,
    /// expires `+` marks and shows the hint. `gesture` is what the Target
    /// knows (a dialog open); the wheel burst is the view's own.
    pub fn tick(&mut self, now: Instant, gesture: Gesture) {
        self.clock = Some(now);
        self.hint = self.gate.hint_visible(now);
        let gesture = Gesture {
            wheel: gesture.wheel || self.wheel.active(now),
            ..gesture
        };
        let applied = self.list.tick(gesture, now);
        self.held = gesture.holds() && self.list.has_pending();
        if applied.is_some() {
            // The parked answer's facets and facts land with its rows.
            if let Some(focus) = self.parked.take() {
                self.take_focus(&focus, true);
                self.error = None;
            }
            self.sync_uids();
            // A selection that fell onto a header moves to a row.
            if !self.selected_row().is_some_and(Row::selectable) {
                let at = self.list.selected().unwrap_or(0);
                let rows = self.selectable_rows();
                let next = rows
                    .iter()
                    .rev()
                    .find(|&&r| r <= at)
                    .or_else(|| rows.first())
                    .copied();
                if let Some(i) = next {
                    self.list.select(i);
                }
            }
        }
    }

    /// When [`Self::tick`] is next due (a parked answer, a mark expiring,
    /// the hint, a wheel burst ending).
    pub fn deadline(&self) -> Option<Instant> {
        let clock = self.clock?;
        let due = [
            self.list.next_due(clock),
            self.gate.hint_due(clock),
            self.wheel.ends(clock),
        ]
        .into_iter()
        .flatten()
        .min()?;
        Some(if self.held {
            due.max(clock + HOLD_POLL)
        } else {
            due
        })
    }

    /// The list area is `rows` tall (layout feedback). Returns whether that
    /// changed what is drawn.
    pub fn set_view_rows(&mut self, rows: u16) -> bool {
        let before = self.list.scroll();
        let resized = self.view_rows != rows;
        self.view_rows = rows;
        // The selection is not pulled back into view here: the badge and
        // the wheel may leave it off screen on purpose.
        self.list.set_viewport(usize::from(rows));
        resized || before != self.list.scroll()
    }

    /// Scrolls the selection into the viewport (the list's own clamp).
    fn keep_selection_in_view(&mut self) {
        if let Some(i) = self.list.selected() {
            self.list.select(i);
        }
    }

    /// The `N new ↓` badge was clicked: scrolls to the first new row; the
    /// selection does not move.
    pub fn show_new(&mut self) {
        self.list.acknowledge();
        self.list.show_new();
    }

    /// Moves the selection by `delta` rows (a mouse wheel in the list); a
    /// wheel burst holds live updates.
    pub fn scroll_by(&mut self, delta: i32, now: Instant) {
        self.wheel.note(now);
        self.clock = Some(now);
        self.step(isize::try_from(delta).unwrap_or(0));
    }

    /// Selects the row a click landed on (`row` is the hit id the last
    /// frame drew it with) if it is selectable.
    pub fn select_row(&mut self, row: u64) {
        self.list.acknowledge();
        let at = self
            .by_uid
            .get(&row)
            .and_then(|k| self.list.index_of(k))
            .filter(|i| self.list.row(*i).is_some_and(Row::selectable));
        if let Some(i) = at {
            self.list.select(i);
        }
    }

    /// Stands on the selected row's entity (Enter, or a double click).
    pub fn focus_selected(&mut self, cx: &mut ToolCx) {
        let node = match self.selected_row().map(|r| &r.kind) {
            Some(RowKind::Neighbor(_, n) | RowKind::Root(n)) => Some(n.clone()),
            Some(RowKind::Enrich(a)) => {
                let label = stub_label(&a.target);
                Some(EntityNode::new(a.target.clone(), label, None))
            }
            _ => None,
        };
        if let Some(node) = node {
            self.focus_node(node, cx);
        }
    }

    /// Handles a list action while the Graph view is focused. Returns whether
    /// it was consumed (so the app's default navigation does not also run).
    pub fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        // P6 rule 6: the next key clears the `+` marks.
        self.list.acknowledge();
        match action {
            Action::ScrollUp => {
                self.step(-1);
                true
            }
            Action::ScrollDown => {
                self.step(1);
                true
            }
            Action::ScrollTop => {
                self.first();
                true
            }
            Action::ScrollBottom => {
                self.last();
                true
            }
            Action::PageUp => {
                self.step(-PAGE);
                true
            }
            Action::PageDown => {
                self.step(PAGE);
                true
            }
            Action::Confirm => {
                self.focus_selected(cx);
                true
            }
            // Esc / Back-chord steps back through the trail; it bubbles up (so
            // the app can leave the view) only when there is nowhere to go.
            Action::Cancel | Action::RecastHistoryPrev => self.back(cx),
            Action::RecastHistoryNext => self.forward(cx),
            Action::Key(chord) if chord.mods == Mods::NONE => match chord.key {
                Key::Up => {
                    self.step(-1);
                    true
                }
                Key::Down => {
                    self.step(1);
                    true
                }
                Key::Enter => {
                    self.focus_selected(cx);
                    true
                }
                Key::Left | Key::Esc => self.back(cx),
                Key::Right => self.forward(cx),
                _ => false,
            },
            _ => false,
        }
    }

    // -- selection helpers --------------------------------------------------

    fn selectable_rows(&self) -> Vec<usize> {
        self.list
            .rows()
            .enumerate()
            .filter(|(_, r)| r.selectable())
            .map(|(i, _)| i)
            .collect()
    }

    fn step(&mut self, delta: isize) {
        let rows = self.selectable_rows();
        let n = rows.len();
        if n == 0 {
            return;
        }
        let at = self
            .list
            .selected()
            .and_then(|s| rows.iter().position(|&r| r == s));
        let next = match at {
            Some(i) => {
                let i = isize::try_from(i).unwrap_or(0) + delta;
                let max = isize::try_from(n - 1).unwrap_or(0);
                usize::try_from(i.clamp(0, max)).unwrap_or(0)
            }
            None if delta >= 0 => 0,
            None => n - 1,
        };
        if let Some(&r) = rows.get(next) {
            self.list.select(r);
        }
    }

    fn first(&mut self) {
        if let Some(&r) = self.selectable_rows().first() {
            self.list.select(r);
        }
    }

    fn last(&mut self) {
        if let Some(&r) = self.selectable_rows().last() {
            self.list.select(r);
        }
    }

    /// Gives every shown row a hit id (kept for a row that stays) and drops
    /// the ids of rows that went away.
    fn sync_uids(&mut self) {
        let keys: Vec<RowKey> = self.list.rows().map(|r| r.key.clone()).collect();
        let live: std::collections::HashSet<&RowKey> = keys.iter().collect();
        self.uids.retain(|k, _| live.contains(k));
        self.by_uid.retain(|_, k| live.contains(k));
        for key in &keys {
            if !self.uids.contains_key(key) {
                let uid = self.next_uid;
                self.next_uid = self.next_uid.wrapping_add(1);
                self.uids.insert(key.clone(), uid);
                self.by_uid.insert(uid, key.clone());
            }
        }
    }

    /// True while counts are lower bounds (the world is still building).
    fn so_far(&self) -> bool {
        self.building || self.gate.building()
    }
}

// -- row model --------------------------------------------------------------

/// Numbers repeated keys so every key of one answer is distinct.
#[derive(Default)]
struct Occurrences(HashMap<(String, RowRef), u16>);

impl Occurrences {
    fn next(&mut self, tag: String, r: &RowRef) -> u16 {
        let n = self.0.entry((tag, r.clone())).or_insert(0);
        let at = *n;
        *n = n.saturating_add(1);
        at
    }
}

/// The entry list's rows.
fn root_rows(roots: &[EntityNode]) -> Vec<Row> {
    if roots.is_empty() {
        return Vec::new();
    }
    let mut seen = Occurrences::default();
    let mut rows = vec![Row {
        key: RowKey::Section(None),
        kind: RowKind::Section(format!("Hosts ({})", roots.len())),
    }];
    rows.extend(roots.iter().map(|n| Row {
        key: RowKey::Root(
            n.entity.clone(),
            seen.next(String::new(), &RowRef::Ref(n.entity.clone())),
        ),
        kind: RowKind::Root(n.clone()),
    }));
    rows
}

/// A focused entity's rows: enrichment first, then the neighbour groups in
/// the world's stable order.
fn focus_rows(focus: &EntityFocus) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut seen = Occurrences::default();
    let here = standing_host(focus);
    let here = here.as_ref();
    // Reverse enrichment first (a request's cross-references, §4). Marked
    // "derived" so it reads as computed-from-history, not verified fact.
    if let Some(enrich) = &focus.enrichment {
        if !enrich.lines.is_empty() {
            rows.push(Row {
                key: RowKey::Section(None),
                kind: RowKind::Section(format!("Enrichment (derived · {})", enrich.lines.len())),
            });
            for a in &enrich.lines {
                let tag = annotation_tag(a.kind);
                let at = RowRef::of(&a.target, here);
                let n = seen.next(tag.to_owned(), &at);
                rows.push(Row {
                    key: RowKey::Enrich(tag, at, n),
                    kind: RowKind::Enrich(a.clone()),
                });
            }
        }
    }
    // Typed neighbours, grouped with bounded counts.
    for group in &focus.neighbors.groups {
        if group.nodes.is_empty() {
            continue;
        }
        rows.push(Row {
            key: RowKey::Section(Some(group.kind)),
            kind: RowKind::Section(format!("{} ({})", group.kind.label(), group.total.label())),
        });
        for node in &group.nodes {
            let at = RowRef::of(&node.entity, here);
            let n = seen.next(group.kind.label().to_owned(), &at);
            rows.push(Row {
                key: RowKey::Neighbor(group.kind, at, n),
                kind: RowKind::Neighbor(group.kind, node.clone()),
            });
        }
    }
    rows
}

/// The host the standing node sits on (its own key's root host; for a
/// path, which has no key of its own, the host of its method endpoints),
/// the anchor of [`RowRef::Here`].
fn standing_host(focus: &EntityFocus) -> Option<HostKey> {
    let view = &focus.view;
    let own = view
        .resolved
        .as_ref()
        .unwrap_or(&view.entity)
        .durable()
        .and_then(|k| k.root_host())
        .cloned();
    own.or_else(|| {
        focus
            .neighbors
            .groups
            .iter()
            .filter(|g| g.kind == GroupKind::Endpoints)
            .flat_map(|g| g.nodes.iter())
            .find_map(|n| n.entity.durable().and_then(|k| k.root_host()).cloned())
    })
}

/// A stable tag per enrichment kind (part of a row's key).
fn annotation_tag(kind: EntityAnnotationKind) -> &'static str {
    match kind {
        EntityAnnotationKind::Old(AnnotationKind::OpenPort) => "port",
        EntityAnnotationKind::Old(AnnotationKind::ParamCrossRef) => "param",
        EntityAnnotationKind::Old(AnnotationKind::JwtCookie) => "jwt",
        EntityAnnotationKind::Old(AnnotationKind::Lineage) => "lineage",
        EntityAnnotationKind::ParamHere => "here",
        EntityAnnotationKind::Canary => "canary",
    }
}

/// A placeholder label from a bare ref (refined once the focus answer
/// arrives). Keeps the breadcrumb readable before the query returns.
fn stub_label(r: &EntityRef) -> String {
    match r.to_node() {
        Some(NodeId::Request(id)) => format!("request {id}"),
        Some(NodeId::Host(h)) => h,
        Some(NodeId::Service { host, port }) => format!("{host}:{port}"),
        Some(NodeId::Endpoint { path, .. }) if r.durable().is_none() => path,
        Some(NodeId::ParamName(n)) => n,
        Some(NodeId::ParamValue { name, value }) => format!("{name}={value}"),
        Some(NodeId::Cookie(n)) => n,
        Some(NodeId::Jwt(_)) => "JWT".to_owned(),
        Some(NodeId::Cred(k)) => k,
        Some(NodeId::Finding(f)) => format!("finding {f}"),
        Some(NodeId::InsertionPoint { taxonomy, .. }) => taxonomy,
        Some(NodeId::Session(s)) => s,
        // A method endpoint, a plugin's entity: its ref text says it.
        Some(NodeId::Endpoint { .. }) | None => r.to_string(),
    }
}

/// An enrichment line's leading glyph (drives its colour in the list).
fn enrich_glyph(kind: EntityAnnotationKind) -> &'static str {
    match kind {
        EntityAnnotationKind::Old(AnnotationKind::OpenPort) => "◆",
        EntityAnnotationKind::Old(AnnotationKind::ParamCrossRef)
        | EntityAnnotationKind::ParamHere => "↔",
        EntityAnnotationKind::Old(AnnotationKind::JwtCookie) => "⚿",
        EntityAnnotationKind::Old(AnnotationKind::Lineage) => "↳",
        EntityAnnotationKind::Canary => "●",
    }
}

/// Untrusted text through the escape model (control bytes, bidi and
/// zero-width marks as visible escapes), one line.
fn esc(s: &str) -> String {
    escaped_text(s)
}

/// The facet counts shown, zero facets omitted (QA review #18: the line
/// never reads `… 0 … 0`). Spec P2: endpoints count method + path.
fn facet_parts(f: &EntityFacets) -> Vec<(&'static str, Count)> {
    [
        ("hosts", f.hosts),
        ("services", f.services),
        ("endpoints", f.endpoints),
        ("requests", f.requests),
        ("findings", f.findings),
    ]
    .into_iter()
    .filter(|(_, c)| c.value() > 0)
    .collect()
}

/// A one-line facet summary for the pane's bottom border, at most `max`
/// cells: graph-wide, or `so far` while the world is still reading history,
/// with the `↻ reading history` hint once it shows (spec P6 rule 8). When
/// short, facets give way from the right; the hint stays (P6 narrow).
fn facet_line(f: Option<&EntityFacets>, so_far: bool, hint: bool, max: u16) -> String {
    let mut parts: Vec<String> = f
        .map(facet_parts)
        .unwrap_or_default()
        .into_iter()
        .map(|(label, c)| format!("{label} {}", c.label()))
        .collect();
    let scope = if so_far { "so far" } else { "graph-wide" };
    let line = |parts: &[String]| {
        let mut all = parts.to_vec();
        if hint {
            all.push("↻ reading history".to_owned());
        }
        if all.is_empty() {
            String::new()
        } else {
            format!("facets ({scope}): {}", all.join(" · "))
        }
    };
    while !parts.is_empty() && crate::ui::width(&line(&parts)) > max {
        parts.pop();
    }
    columns::fit(&line(&parts), max)
}

/// The lines shown under the breadcrumb: why the world does not track the
/// standing node, then the card facts (P1 joined, P5 tags and note).
fn fact_lines(g: &GraphView) -> Vec<(String, Option<EditLine>)> {
    let mut out = Vec::new();
    if let Some(focus) = &g.focus {
        if let Tracked::NotTracked(why) = &focus.view.tracked {
            out.push((
                format!("Not tracked as a {} · {why}", focus.view.kind.word()),
                None,
            ));
        }
    }
    if let Some(facts) = &g.facts {
        out.extend(facts.lines.iter().cloned());
    }
    out
}

/// The `N new ↓` / `N new ↑` badge text, when new rows are off screen.
fn badge_text(g: &GraphView) -> Option<String> {
    let b = g.list.badge();
    if b.below > 0 {
        Some(format!("{} new ↓", b.below))
    } else if b.above > 0 {
        Some(format!("{} new ↑", b.above))
    } else {
        None
    }
}

// -- rendering --------------------------------------------------------------

/// From this pane width the Graph view uses the wide three-column layout
/// (breadcrumb/node · neighbour groups · detail/enrichment), falling back to
/// the stacked single column below it (QA-1243, menu-layout §7.3).
const WIDE: u16 = 120;

/// Most rows one fact wraps to in the wide layout's left column.
const FACT_ROWS: usize = 3;

/// Draws the Graph view: the focused entity's neighbours grouped, with
/// enrichment lines, a breadcrumb, card facts and facet counts. Pure;
/// records one `HitTarget::Row` per selectable row, per breadcrumb crumb
/// and for the `N new` badge (menu-layout §7.3). A single stacked column
/// below [`WIDE`], a three-column layout at or above it (QA-1243).
pub fn render(
    t: &Target,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let g = &t.graph;
    let focused = cx.show_focus && t.modal.is_none() && t.graph_panes.focus() == GRAPH;
    let title = match g.trail.last() {
        Some(node) => format!("Graph · {}", columns::fit(&esc(&node.label), 48)),
        None => "Graph".to_owned(),
    };
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let content = padded(inner, theme);
    if content.height < 2 || content.width < 8 {
        return;
    }
    // The wide form needs a focused node (a flat host list gains nothing from
    // three columns); it falls back to stacked otherwise (QA-1243).
    if rect.width >= WIDE && g.focus.is_some() {
        render_wide(g, index, content, frame, hits, theme);
    } else {
        render_stacked(g, index, content, rect, frame, hits, theme);
    }
}

/// The stacked single column (≤ `WIDE`, and the entry-host list at any width):
/// a clickable breadcrumb row (with the `N new` badge at its end), the card
/// facts, the neighbour/enrichment list, and facet counts on the bottom
/// border.
fn render_stacked(
    g: &GraphView,
    index: TabId,
    content: Rect,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &crate::theme::Theme,
) {
    // Bottom border: facet counts (graph-wide, or so far + the hint).
    let facets = facet_line(
        g.focus.as_ref().map(|f| &f.facets),
        g.so_far(),
        g.hint,
        rect.width.saturating_sub(6),
    );
    if !facets.is_empty() {
        let line = Line::from(Span::styled(facets, theme.muted()));
        crate::tools::border::draw_line(&line, rect, frame.buffer_mut(), theme);
    }
    // A breadcrumb row at the top, always rooted at "Hosts ›" (QA review #13)
    // so the trail and the way back are visible even at depth 1; each crumb is
    // a hit target (QA-1266). The badge takes the row's right end.
    let mut crumb_row = Rect {
        height: 1,
        ..content
    };
    if let Some(badge) = badge_text(g) {
        let w = crate::ui::width(&badge);
        if w.saturating_add(4) < crumb_row.width {
            let x = crumb_row.right().saturating_sub(w);
            draw_badge(&badge, x, crumb_row.y, index, frame, hits, theme);
            crumb_row.width = crumb_row.width.saturating_sub(w.saturating_add(1));
        }
    }
    render_crumbs_row(g, index, crumb_row, frame, hits, theme);
    let mut y = content.y.saturating_add(1);
    for (fact, cmd) in fact_lines(g) {
        if y >= content.bottom().saturating_sub(1) {
            break;
        }
        frame.buffer_mut().set_string(
            content.x,
            y,
            columns::fit(&esc(&fact), content.width),
            theme.muted(),
        );
        edit_hit(
            cmd,
            Rect {
                y,
                height: 1,
                ..content
            },
            hits,
        );
        y = y.saturating_add(1);
    }
    let body = Rect {
        y,
        height: content.bottom().saturating_sub(y),
        ..content
    };
    draw_list(g, index, body, frame, hits, theme);
}

/// A `tags` / `note` line is a button for its dialog (EG5b, spec P5b).
fn edit_hit(line: Option<EditLine>, r: Rect, hits: &mut HitMap) {
    let button = |cmd| HitTarget::Button(Box::new(Action::GraphEdit(cmd)));
    match line {
        _ if r.height == 0 => {}
        None => {}
        Some(EditLine::One(cmd)) => hits.push(r, button(cmd)),
        Some(EditLine::Both) => {
            hits.push(r, button(GraphEditCmd::TagAdd));
            // The word `note` on the first row (pushed later: it wins).
            let at = u16::try_from(columns::cells(BOTH_EMPTY_PREFIX)).unwrap_or(u16::MAX);
            let word = u16::try_from(columns::cells("note")).unwrap_or(4);
            if r.width >= at.saturating_add(word) {
                hits.push(
                    Rect::new(r.x.saturating_add(at), r.y, word, 1),
                    button(GraphEditCmd::NoteEdit),
                );
            }
        }
    }
}

impl GraphView {
    /// Why an edit of `entity` would be refused now, when it is the
    /// standing entity whose facts were read (EG5b review).
    pub fn edit_block_for(&self, entity: &EntityRef) -> Option<hexe_core::graph::view::EditBlock> {
        if self.focused_ref() != Some(entity) {
            return None;
        }
        self.facts.as_ref().and_then(|f| f.block)
    }
}

/// The `N new ↓` badge: a button (scrolls to the first new row).
fn draw_badge(
    text: &str,
    x: u16,
    y: u16,
    index: TabId,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &crate::theme::Theme,
) {
    let w = crate::ui::width(text);
    frame
        .buffer_mut()
        .set_string(x, y, text, Style::default().fg(theme.ok));
    hits.push(
        Rect {
            x,
            y,
            width: w,
            height: 1,
        },
        HitTarget::Row {
            tool: index,
            pane: GRAPH_BADGE,
            row: 0,
        },
    );
}

/// The wide three-column layout (≥ `WIDE`, focused node): left = vertical
/// breadcrumb + facts + badge + facets; middle = the neighbour/enrichment
/// list; right = the selected node's detail and the request's
/// reverse-enrichment (QA-1243).
fn render_wide(
    g: &GraphView,
    index: TabId,
    content: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &crate::theme::Theme,
) {
    let cols = Layout::horizontal([
        Constraint::Percentage(27),
        Constraint::Length(1),
        Constraint::Percentage(43),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .split(content);
    let (left, mid, right) = (cols[0], cols[2], cols[4]);
    // Thin rules in the gutters.
    for gut in [cols[1], cols[3]] {
        for y in gut.y..gut.bottom() {
            frame.buffer_mut().set_string(gut.x, y, "│", theme.muted());
        }
    }
    render_left_col(g, index, left, frame, hits, theme);
    draw_list(g, index, mid, frame, hits, theme);
    render_detail_col(g, right, frame, theme);
}

/// One muted or bold line of the wide layout's left column.
fn left_line(text: &str, style: Style, area: Rect, y: u16, frame: &mut Frame) {
    frame.render_widget(
        Paragraph::new(Span::styled(crate::ui::ellipsize(text, area.width), style)),
        Rect {
            y,
            height: 1,
            ..area
        },
    );
}

/// The wide layout's left column: the vertical breadcrumb (clickable crumbs),
/// the card facts, the `N new` badge, and the facet counts.
fn render_left_col(
    g: &GraphView,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &crate::theme::Theme,
) {
    let crumbs = crumb_labels(g);
    let bold = Style::default().fg(theme.text).add_modifier(Modifier::BOLD);
    let mut y = area.y;
    for (ci, label) in crumbs.iter().enumerate() {
        if y >= area.bottom() {
            break;
        }
        let indent = "  ".repeat(ci);
        let standing = ci + 1 == crumbs.len();
        let prefix = if ci == 0 { "" } else { "› " };
        let text = format!("{indent}{prefix}{label}");
        let style = if standing { bold } else { theme.muted() };
        left_line(&text, style, area, y, frame);
        // Every crumb but the one we stand on navigates back to its depth.
        if !standing {
            hits.push(
                Rect {
                    y,
                    height: 1,
                    ..area
                },
                HitTarget::Row {
                    tool: index,
                    pane: GRAPH_CRUMB,
                    row: u64::try_from(ci).unwrap_or(u64::MAX),
                },
            );
        }
        y = y.saturating_add(1);
    }
    // The column is narrow: a fact wraps, at most three rows (the escape
    // model's cap), the last one cut.
    for (fact, cmd) in fact_lines(g) {
        // The merged empty line never wraps mid-word: a short form first.
        let fact = match cmd {
            Some(EditLine::Both) if columns::cells(&fact) > usize::from(area.width) => {
                format!("{BOTH_EMPTY_PREFIX}note  {BOTH_EMPTY_SHORT}")
            }
            _ => fact,
        };
        let rows = crate::ui::escape::wrap_escaped(&fact, theme.muted(), theme, area.width);
        let cut = rows.len() > FACT_ROWS;
        let shown = u16::try_from(rows.len().min(FACT_ROWS)).unwrap_or(1);
        let h = shown.min(area.bottom().saturating_sub(y));
        edit_hit(
            cmd,
            Rect {
                y,
                height: h,
                ..area
            },
            hits,
        );
        for (i, line) in rows.into_iter().take(FACT_ROWS).enumerate() {
            if y >= area.bottom() {
                break;
            }
            let line = if cut && i + 1 == FACT_ROWS {
                let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
                Line::from(Span::styled(
                    columns::fit(&format!("{text}…"), area.width),
                    theme.muted(),
                ))
            } else {
                line
            };
            frame.render_widget(
                Paragraph::new(line),
                Rect {
                    y,
                    height: 1,
                    ..area
                },
            );
            y = y.saturating_add(1);
        }
    }
    if let Some(badge) = badge_text(g) {
        if y < area.bottom() {
            draw_badge(&badge, area.x, y, index, frame, hits, theme);
            y = y.saturating_add(1);
        }
    }
    // Facets, below a blank line.
    let Some(focus) = &g.focus else {
        return;
    };
    y = y.saturating_add(1);
    let facets = facet_parts(&focus.facets);
    if (facets.is_empty() && !g.hint) || y >= area.bottom() {
        return;
    }
    let head = if g.so_far() {
        "Facets (so far)"
    } else {
        "Facets"
    };
    left_line(head, bold, area, y, frame);
    y = y.saturating_add(1);
    let mut lines: Vec<String> = facets
        .into_iter()
        .map(|(label, c)| format!("{label}  {}", c.label()))
        .collect();
    if g.hint {
        lines.push("↻ reading history".to_owned());
    }
    for line in lines {
        if y >= area.bottom() {
            break;
        }
        left_line(&line, theme.muted(), area, y, frame);
        y = y.saturating_add(1);
    }
}

/// The wide layout's right column: the selected node's detail, then the
/// focused request's reverse-enrichment lines (QA-1243; read-only — the
/// enrichment rows stay selectable in the middle list).
fn render_detail_col(g: &GraphView, area: Rect, frame: &mut Frame, theme: &crate::theme::Theme) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let header = |s: &str| {
        Line::from(Span::styled(
            s.to_owned(),
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ))
    };
    if let Some(sel) = g.selected_row() {
        lines.push(header("Detail"));
        lines.extend(detail_lines(sel, theme));
    }
    if let Some(focus) = &g.focus {
        if let Some(enrich) = &focus.enrichment {
            if !enrich.lines.is_empty() {
                lines.push(Line::default());
                lines.push(header("Enrichment (derived)"));
                for a in &enrich.lines {
                    let glyph = enrich_glyph(a.kind);
                    lines.push(Line::from(Span::styled(
                        format!("{glyph} {}", esc(&a.text)),
                        theme.muted(),
                    )));
                }
            }
        }
    }
    frame.render_widget(
        Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: true }),
        area,
    );
}

/// The crumb labels, rooted at "Hosts" (index 0 = the roots list; index `i` =
/// trail depth `i`), escaped.
fn crumb_labels(g: &GraphView) -> Vec<String> {
    let mut crumbs = vec!["Hosts".to_owned()];
    crumbs.extend(g.trail.iter().map(|n| esc(&n.label)));
    crumbs
}

/// The breadcrumb as one horizontal row (stacked layout), each crumb a hit
/// target so a click navigates back to that depth (QA-1266).
fn render_crumbs_row(
    g: &GraphView,
    index: TabId,
    row: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &crate::theme::Theme,
) {
    let crumbs = crumb_labels(g);
    let sep = " › ";
    let sep_w = crate::ui::width(sep);
    let mut x = row.x;
    let end = row.right();
    for (ci, label) in crumbs.iter().enumerate() {
        if ci > 0 {
            if x.saturating_add(sep_w) > end {
                break;
            }
            frame.buffer_mut().set_string(x, row.y, sep, theme.muted());
            x = x.saturating_add(sep_w);
        }
        if x >= end {
            break;
        }
        let standing = ci + 1 == crumbs.len();
        let avail = end.saturating_sub(x);
        let shown = crate::ui::ellipsize(label, avail);
        let w = crate::ui::width(&shown);
        let style = if standing {
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
        } else {
            theme.muted()
        };
        frame.buffer_mut().set_string(x, row.y, &shown, style);
        if !standing && w > 0 {
            hits.push(
                Rect {
                    x,
                    y: row.y,
                    width: w,
                    height: 1,
                },
                HitTarget::Row {
                    tool: index,
                    pane: GRAPH_CRUMB,
                    row: u64::try_from(ci).unwrap_or(u64::MAX),
                },
            );
        }
        x = x.saturating_add(w);
    }
}

/// Draws the neighbour/enrichment list into `body`, recording the list area
/// and one `HitTarget::Row` (its stable hit id) per selectable row. Shared
/// by both layouts.
fn draw_list(
    g: &GraphView,
    index: TabId,
    body: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &crate::theme::Theme,
) {
    if body.height == 0 || body.width == 0 {
        return;
    }
    hits.note(index, SLOT_GRAPH, LayoutNote::Area(body));

    if g.list.is_empty() {
        let lines: Vec<String> = if let Some(e) = &g.error {
            vec!["Graph unavailable".to_owned(), esc(e)]
        } else if g.req.is_some() {
            vec!["Loading…".to_owned()]
        } else if g.trail.last().is_some() {
            // Standing on a node that has no neighbours (QA-1264 wording).
            GRAPH_NODE_EMPTY.iter().map(|s| (*s).to_owned()).collect()
        } else {
            // The entry list with no hosts yet (QA-1264 wording).
            GRAPH_EMPTY.iter().map(|s| (*s).to_owned()).collect()
        };
        empty_state(&lines, body, frame, theme);
        return;
    }

    let height = usize::from(body.height);
    let len = g.list.len();
    let selected = g.list.selected();
    let top = g.list.scroll().min(len.saturating_sub(1));
    let elsewhere = g.facts.as_ref().map(|f| &f.elsewhere);
    for (k, row) in g.list.rows().enumerate().skip(top).take(height) {
        let y = body.y + u16::try_from(k - top).unwrap_or(0);
        let r = Rect {
            y,
            height: 1,
            ..body
        };
        let is_sel = selected == Some(k) && row.selectable();
        if row.selectable() {
            if let Some(uid) = g.uids.get(&row.key) {
                hits.push(
                    r,
                    HitTarget::Row {
                        tool: index,
                        pane: GRAPH,
                        row: *uid,
                    },
                );
            }
        }
        let new = row.selectable() && g.list.is_new(k);
        let extra = match &row.kind {
            RowKind::Neighbor(GroupKind::Edge(EdgeKind::CarriesParam), node) => elsewhere
                .and_then(|m| m.get(&node.entity))
                .filter(|c| c.value() > 0)
                .map(|c| format!("+{} elsewhere", c.label())),
            _ => None,
        };
        let line = row_line(row, is_sel, new, extra.as_deref(), r.width, theme);
        frame.render_widget(Paragraph::new(line), r);
    }
}

/// The detail lines for a row shown in the wide layout's right column.
fn detail_lines(row: &Row, theme: &crate::theme::Theme) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let text = Style::default().fg(theme.text);
    match &row.kind {
        RowKind::Section(s) => out.push(Line::from(Span::styled(esc(s), theme.muted()))),
        RowKind::Neighbor(kind, node) => {
            out.push(Line::from(Span::styled(esc(&node.label), text)));
            out.push(Line::from(Span::styled(
                format!("{} · {}", kind.label(), kind_title(&node.entity)),
                theme.muted(),
            )));
            if let Some(d) = &node.detail {
                out.push(Line::from(Span::styled(esc(d), theme.muted())));
            }
        }
        RowKind::Root(node) => {
            out.push(Line::from(Span::styled(esc(&node.label), text)));
            out.push(Line::from(Span::styled(
                kind_title(&node.entity).to_owned(),
                theme.muted(),
            )));
        }
        RowKind::Enrich(a) => {
            out.push(Line::from(Span::styled(esc(&a.text), text)));
        }
    }
    out
}

/// The kind word a detail shows (`Request`, `Host`, `endpoint`, …).
fn kind_title(r: &EntityRef) -> &'static str {
    match (r.durable(), r.to_node()) {
        // A method endpoint: its old node is the path; say what it is.
        (Some(_), Some(NodeId::Endpoint { .. })) | (Some(_), Some(NodeId::ParamName(_))) => {
            r.kind_word()
        }
        (_, Some(n)) => n.kind().title(),
        (_, None) => r.kind_word(),
    }
}

/// The empty-state lines for the entry list when there are no hosts yet.
const GRAPH_EMPTY: &[&str] = &[
    "No hosts yet — capture traffic first",
    "Select a host in Services or a row in Proxy, then press .",
    "Pivot (.) anywhere → every sensible next action",
];

/// The empty-state lines when standing on a node that has no neighbours.
const GRAPH_NODE_EMPTY: &[&str] = &[
    "No related nodes",
    "This node has no derived neighbours or enrichment yet",
    "Esc / ← goes back",
];

/// One rendered list line for a row. A new row (P6 rule 6) carries `+` in
/// its marker column (`ok`), or a `new` note when it is selected; `extra`
/// is drawn right-aligned when it fits (P3 `+N elsewhere` drops first).
fn row_line(
    row: &Row,
    selected: bool,
    new: bool,
    extra: Option<&str>,
    width: u16,
    theme: &crate::theme::Theme,
) -> Line<'static> {
    let base = if selected {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let text = match &row.kind {
        RowKind::Section(text) => {
            return Line::from(Span::styled(
                columns::fit(text, width),
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
            ));
        }
        RowKind::Root(node) => node_text(node, "  ", "  "),
        RowKind::Neighbor(kind, node) => {
            // P3: a param's endpoints read `METHOD /path · location · N`.
            let sep = match kind {
                GroupKind::Edge(EdgeKind::AppearedIn) | GroupKind::SameName => " · ",
                _ => "  ",
            };
            node_text(node, "  → ", sep)
        }
        RowKind::Enrich(a) => format!("  {} {}", enrich_glyph(a.kind), esc(&a.text)),
    };
    // Derived readouts are muted (QA review #12: `accent` collided with the
    // selection colour).
    let style = match (&row.kind, selected) {
        (RowKind::Enrich(_), false) => theme.muted(),
        _ => base,
    };
    let text = if new && !selected {
        // The marker column is the row's first cell (always a space).
        text.get(1..).map_or(text.clone(), str::to_owned)
    } else if new {
        format!("{text}  new")
    } else {
        text
    };
    let mut spans = Vec::new();
    let mut room = width;
    if new && !selected {
        spans.push(Span::styled("+", Style::default().fg(theme.ok)));
        room = room.saturating_sub(1);
    }
    let body_w = crate::ui::width(&text);
    let extra_w = extra.map_or(0, crate::ui::width);
    match extra {
        Some(extra) if body_w.saturating_add(extra_w).saturating_add(2) <= room => {
            let gap = room.saturating_sub(body_w).saturating_sub(extra_w);
            spans.push(Span::styled(text, style));
            spans.push(Span::styled(" ".repeat(usize::from(gap)), style));
            spans.push(Span::styled(extra.to_owned(), theme.muted()));
        }
        _ => spans.push(Span::styled(columns::fit(&text, room), style)),
    }
    Line::from(spans)
}

/// A node line's text: `<prefix><label><sep><detail>`, escaped.
fn node_text(node: &EntityNode, prefix: &str, sep: &str) -> String {
    let mut text = format!("{prefix}{}", esc(&node.label));
    if let Some(detail) = &node.detail {
        text.push_str(sep);
        text.push_str(&esc(detail));
    }
    text
}

// -- test seams ---------------------------------------------------------------

#[cfg(test)]
impl GraphView {
    /// Expects the answer to `request` (a live re-ask when `live`), as if
    /// the view had sent it.
    pub(crate) fn test_expect(&mut self, request: RequestId, live: bool) {
        self.req = Some(request);
        self.req_live = live;
    }

    /// Stands on `node` without asking anything (the answer is fed with
    /// [`Self::test_expect`]).
    pub(crate) fn test_stand(&mut self, node: EntityNode) {
        self.trail.push(node);
        self.clear_shown();
    }

    /// The hit id the last answer gave the row showing `label` (a click).
    pub(crate) fn test_uid_of(&self, label: &str) -> Option<u64> {
        self.list
            .rows()
            .find(|r| match &r.kind {
                RowKind::Neighbor(_, n) | RowKind::Root(n) => n.label == label,
                _ => false,
            })
            .and_then(|r| self.uids.get(&r.key).copied())
    }

    /// The labels of the neighbour rows that carry the `+` mark.
    pub(crate) fn test_marked(&self) -> Vec<String> {
        self.list
            .rows()
            .enumerate()
            .filter(|(i, _)| self.list.is_new(*i))
            .filter_map(|(_, r)| match &r.kind {
                RowKind::Neighbor(_, n) | RowKind::Root(n) => Some(n.label.clone()),
                _ => None,
            })
            .collect()
    }

    /// The selected row's label.
    pub(crate) fn test_selected_label(&self) -> Option<String> {
        match self.selected_row().map(|r| &r.kind) {
            Some(RowKind::Neighbor(_, n) | RowKind::Root(n)) => Some(n.label.clone()),
            _ => None,
        }
    }

    /// The selected row's screen offset in the list (row − scroll).
    pub(crate) fn test_selected_offset(&self) -> Option<usize> {
        self.list
            .selected()
            .map(|s| s.saturating_sub(self.list.scroll()))
    }

    /// Whether an answer is parked.
    pub(crate) fn test_pending(&self) -> bool {
        self.list.has_pending()
    }

    /// Whether the view is marked to re-read when shown.
    pub(crate) fn test_stale(&self) -> bool {
        self.stale
    }
}
