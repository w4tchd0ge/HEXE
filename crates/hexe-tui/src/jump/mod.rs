//! Jump mode (`docs/ux/jump.md`): one action puts a short label on every
//! place on screen, typing the label goes there.
//!
//! There is no list of places per view. [`targets`] reads the finished
//! frame: the regions it recorded ([`HitMap`]), topmost first, and the
//! node of the semantic tree each one belongs to. A view that places its
//! nodes and records its regions, as every view has to for the mouse, gets
//! its labels for free; an overlay's backdrop hides what lies beneath it,
//! so an open overlay offers its own places only.
//!
//! **Landing never does anything** ([`Landing`]). A pane is focused, a row
//! or a field takes the click that selects it, a tab is shown. Everything
//! else, every button, is only *held*: marked on screen until `Enter`
//! presses it. What may run at once is decided by role and by the reviewed
//! table in [`goes`]; an action nobody listed is held.
//!
//! **Labels stick to things, not to cells.** The first frame names the
//! targets; the frames after it look each one up by its [`Key`]. A row that
//! moved keeps its label, a new one gets none, and a screen that became
//! another (a window opened, most places gone, a resize) ends the mode
//! ([`Jump::Lost`]), which swallows the keys still on their way for a
//! moment.

mod app;

pub use app::Taken;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use hexe_core::field::FieldKind;
use hexe_core::tree::{AgentExposure, NodeId, NodeKey, NodeSpec, NodeState, Role, TreeText};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::Frame;

use crate::action::{Action, Category, DialogPress, GroupCmd};
use crate::app::AppState;
use crate::dispatch::View;
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tools::tab::TabId;

/// The label letters, best first: the home row, then the keys the strong
/// fingers reach.
pub const LETTERS: [char; 26] = [
    'a', 's', 'd', 'f', 'g', 'h', 'j', 'k', 'l', 'e', 'i', 'r', 'u', 'w', 'o', 't', 'y', 'q', 'p',
    'v', 'n', 'c', 'm', 'b', 'x', 'z',
];

/// How long keys are swallowed after the screen changed under the labels:
/// a letter meant for a label must not reach what took its place.
pub const LOST: Duration = Duration::from_millis(600);

/// A jump mode command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JumpCmd {
    /// Put the labels up (or take them away again).
    Start,
    /// A letter of a label.
    Type(char),
    /// Land on the target with this index among those shown (a click on
    /// its label).
    Land(u16),
    /// Press the held button.
    Press,
    /// Take the labels, or the mark on the held button, away.
    End,
}

impl JumpCmd {
    /// Keymap id, title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        match self {
            Self::Start => ("nav.jump", "Jump to a label", Category::Navigation),
            Self::Type(_) => ("mouse.jump_letter", "Jump: letter", Category::Mouse),
            Self::Land(_) => ("mouse.jump_land", "Jump: go to a label", Category::Mouse),
            Self::Press => (
                "mouse.jump_press",
                "Jump: press the button",
                Category::Mouse,
            ),
            Self::End => ("mouse.jump_end", "Jump: cancel", Category::Mouse),
        }
    }
}

/// What a target is, from frame to frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    /// A tree node with an id of its own (never an ordinal), and what a
    /// press on it runs: a button that changed its action is another.
    Node(NodeId, Option<Box<Action>>),
    /// A region with no such node: what it is, and which one of its kind.
    Region(HitTarget, usize),
    /// A list row with no id: the region and the text on it. The row's
    /// index alone would be another item after an insert.
    Row(HitTarget, String),
}

/// What typing a target's label does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Landing {
    /// Focus this pane.
    Pane(TabId, usize),
    /// Click it: a row or a field is focused and selected.
    Click,
    /// Run the action: it only shows or focuses something ([`goes`]).
    Go(Box<Action>),
    /// Mark the button; `Enter` runs the action.
    Hold(Box<Action>),
}

/// One place on screen a label goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Its identity.
    pub key: Key,
    /// Its cells (the first of its regions).
    pub rect: Rect,
    /// Where its label goes: a cell nothing covers.
    pub at: Position,
    /// Where a click on it goes.
    pub click: Position,
    /// The region a click hits.
    pub hit: HitTarget,
    /// What landing does.
    pub landing: Landing,
    /// Its name (untrusted where the node's label is).
    pub name: TreeText,
    /// Its tree node.
    pub node: Option<NodeId>,
    /// A list row: it may come and go while the labels are up.
    pub row: bool,
}

/// A target with its label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Labelled {
    /// The target.
    pub target: Target,
    /// One or two letters.
    pub label: String,
}

/// Jump mode, while it is on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Jump {
    /// Asked for; the next frame names the targets.
    #[default]
    Asked,
    /// The labels are up.
    Pick {
        /// The labels as last drawn.
        shown: Vec<Labelled>,
        /// The first letter of a two-letter label, once typed.
        typed: Option<char>,
        /// How many windows lay over the screen.
        windows: usize,
    },
    /// A button is held.
    Held(Box<Target>),
    /// The screen changed: keys are swallowed until then.
    Lost(Instant),
}

impl Jump {
    /// The labels are up, or about to be.
    pub fn picking(&self) -> bool {
        matches!(self, Self::Asked | Self::Pick { .. })
    }

    /// The labels on screen (none unless picking).
    pub fn shown(&self) -> &[Labelled] {
        match self {
            Self::Pick { shown, .. } => shown,
            _ => &[],
        }
    }
}

/// Actions that only focus, select or open a field, by id: the reviewed
/// table beside [`crate::shell::tree::exposure`]'s navigation. They send
/// nothing, store nothing and change no scope.
const FOCUSES: &[&str] = &[
    "mouse.ritual_section",
    "recast.history_select",
    "recast.edit_target",
    "ritual.edit_target",
    "setup.row",
    "setup.check",
    "terminal.select",
    "theme.palette_row",
    "tutorial.question_row",
];

/// Tabs that are held like a button: showing the page starts the browser
/// that renders it.
const HELD_TABS: &[&str] = &["render.show"];

/// Whether landing on a target of `role` runs `action` at once: it goes to
/// a tab, a lens, a list's entry or a field, and does nothing else.
/// Everything not named here is held for `Enter`.
pub fn goes(role: Option<&Role>, action: &Action) -> bool {
    use crate::entity_edit::EditClick;
    use crate::scan_params::ParamsClick;
    use crate::tools::quick_cast_form::CastFormClick;
    let field = matches!(
        action,
        Action::ScanParamsClick(ParamsClick::Field(_))
            | Action::EntityEditClick(EditClick::Field | EditClick::Tag(_))
            | Action::CastForm(CastFormClick::Field(_))
    );
    // One action for all a group dialog's parts, its buttons too.
    if let Action::RecastGroup(GroupCmd::Press(p)) = action {
        return matches!(p, DialogPress::Field(_) | DialogPress::Row(_));
    }
    if field || FOCUSES.contains(&action.id()) {
        return true;
    }
    match role {
        Some(Role::Tab) => !HELD_TABS.contains(&action.id()),
        Some(Role::TextInput | Role::MultilineTextInput | Role::SearchBox) => true,
        Some(Role::Field(kind)) => !matches!(
            kind,
            FieldKind::Bool { .. } | FieldKind::Toggle { .. } | FieldKind::Choice { .. }
        ),
        Some(Role::ListItem | Role::TreeItem | Role::Row) => {
            crate::shell::tree::exposure(action) == AgentExposure::Read
        }
        _ => false,
    }
}

/// The action a press on `hit` runs.
fn press_of(hit: &HitTarget) -> Option<&Action> {
    match hit {
        HitTarget::Button(a) | HitTarget::ReleaseButton(a) => Some(a),
        HitTarget::Label { press, .. } => Some(press),
        _ => None,
    }
}

/// What the button on row `y` of `rect` says, without its frame and marks.
fn caption(buf: &Buffer, rect: Rect, y: u16) -> Option<String> {
    let text: String = (rect.left()..rect.right())
        .filter_map(|x| buf.cell((x, y)).map(|c| c.symbol()))
        .collect();
    let text = text.trim_matches(|c: char| !c.is_alphanumeric());
    (!text.is_empty()).then(|| text.to_owned())
}

/// The places on the screen `hits` was recorded from, in reading order.
/// `area` is the screen without the status line, whose hints say what the
/// keys do and are no places.
pub fn targets(hits: &HitMap, view: Option<&View>, area: Rect, buf: &Buffer) -> Vec<Target> {
    let regions = hits.regions();
    // What each action's node is, for a control that has no node region of
    // its own (the shell's chrome): a tab or an entry before anything else.
    let owner = |action: &Action| {
        let view = view?;
        let (mut found, mut off) = (None, None);
        for (id, _, runs) in view.actions().0 {
            if runs != action {
                continue;
            }
            match view.tree().get(*id) {
                // Off or out of sight here, the same action may be on
                // elsewhere.
                Some(n) if n.state.contains(NodeState::HIDDEN) => {}
                Some(n) if n.state.contains(NodeState::DISABLED) => off = off.or(Some(n)),
                Some(n) if matches!(n.role, Role::Tab | Role::ListItem) => return Some(n),
                n => found = found.or(n),
            }
        }
        found.or(off)
    };
    let own = |region: &HitTarget| match region {
        HitTarget::Node(id) => view.and_then(|v| v.tree().get(*id)),
        _ => None,
    };
    // A heading sorts its column; the column menu does that by key. Its
    // cells count as the pane's.
    let heading = |region: &HitTarget| {
        let node = own(region).or_else(|| press_of(hits.lower(region)).and_then(owner));
        node.is_some_and(|n| n.role == Role::ColumnHeader)
    };
    // Which region is topmost at each cell; and which cells lie on a row.
    let cells = usize::from(area.width) * usize::from(area.height);
    let index = |x: u16, y: u16| {
        usize::from(y - area.y) * usize::from(area.width) + usize::from(x - area.x)
    };
    let mut top: Vec<Option<usize>> = vec![None; cells];
    let mut on_row: Vec<bool> = vec![false; cells];
    for (i, (rect, target)) in regions.iter().enumerate() {
        if heading(target) {
            continue;
        }
        let is_row = matches!(hits.lower(target), HitTarget::Row { .. });
        for p in rect.intersection(area).positions() {
            let at = index(p.x, p.y);
            if let (Some(t), Some(r)) = (top.get_mut(at), on_row.get_mut(at)) {
                *t = Some(i);
                *r = is_row || (*r && rect.width <= 2);
            }
        }
    }
    // The free cells of each region, in reading order.
    let mut free: Vec<Vec<Position>> = vec![Vec::new(); regions.len()];
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(f) = top
                .get(index(x, y))
                .copied()
                .flatten()
                .and_then(|i| free.get_mut(i))
            {
                f.push(Position::new(x, y));
            }
        }
    }
    let mut out: Vec<Target> = Vec::new();
    let mut twins: HashMap<String, usize> = HashMap::new();
    for ((rect, region), free) in regions.iter().zip(&free) {
        let Some(first) = free.first().copied() else {
            continue;
        };
        let hit = hits.lower(region);
        let own = own(region);
        let is_row = matches!(
            hit,
            HitTarget::Row { .. } | HitTarget::MenuRow { .. } | HitTarget::PaletteRow(_)
        );
        let press = press_of(hit);
        // A cell of a row that does something else (its mark, its note):
        // part of the row, no place of its own.
        let in_row = on_row.get(index(first.x, first.y)).copied() == Some(true);
        if press.is_some() && rect.width <= 2 && in_row {
            continue;
        }
        // The row's node, where the row records its rect beside its region.
        let node = own
            .or_else(|| {
                let (_, id, _) = hits
                    .layout()
                    .iter()
                    .rev()
                    .find(|(r, _, _)| is_row && r.y == rect.y && r.contains(first))?;
                let n = view?.tree().get(*id)?;
                matches!(n.role, Role::Row | Role::ListItem | Role::TreeItem).then_some(n)
            })
            .or_else(|| press.and_then(owner));
        // A control of the shell or a window is called what it says.
        let named_by = node.filter(|_| own.is_some() || is_row);
        // A menu's row that is off says why when it is pressed.
        if own.is_some_and(|n| n.state.contains(NodeState::DISABLED)) {
            continue;
        }
        let landing = match (hit, press) {
            (HitTarget::Pane { tool, pane }, _) => Landing::Pane(*tool, *pane),
            (HitTarget::Point { index, .. }, _) => {
                Landing::Hold(Box::new(Action::InsertionOpenAt(*index)))
            }
            (_, Some(a)) if goes(node.map(|n| &n.role), a) => Landing::Go(Box::new(a.clone())),
            (_, Some(a)) => Landing::Hold(Box::new(a.clone())),
            _ if is_row => Landing::Click,
            _ => continue,
        };
        let named = node
            .filter(|_| own.is_some() || is_row)
            .filter(|n| !matches!(n.key, NodeKey::Ordinal(_)));
        let key = match named {
            Some(n) => Key::Node(n.id, press.cloned().map(Box::new)),
            None if is_row => {
                let text = rect
                    .intersection(area)
                    .columns()
                    .filter_map(|c| buf.cell(c.as_position()).map(|c| c.symbol()))
                    .collect();
                Key::Row(hit.clone(), text)
            }
            None => Key::Region(hit.clone(), 0),
        };
        // A place drawn in pieces is one place; two buttons that do the
        // same are two.
        let joined = |t: &Target| {
            t.key == key
                || matches!((&t.landing, &landing), (Landing::Pane(..), l) if t.landing == *l)
        };
        let one = !matches!(key, Key::Region(..)) || matches!(landing, Landing::Pane(..));
        if one && out.iter().any(joined) {
            continue;
        }
        let key = match key {
            Key::Region(h, _) if !matches!(landing, Landing::Pane(..)) => {
                let n = twins.entry(format!("{h:?}")).or_default();
                *n += 1;
                Key::Region(h, *n)
            }
            k => k,
        };
        // Room for two letters where there is any, so no label runs into
        // its neighbour's.
        let roomy = |p: &&Position| {
            (1..3).all(|d| {
                free.binary_search_by_key(&(p.y, p.x + d), |q| (q.y, q.x))
                    .is_ok()
            })
        };
        // A panel of three rows is a frame around its words.
        let words = |p: &&Position| press.is_none() || rect.height != 3 || p.y == rect.y + 1;
        let at = free
            .iter()
            .filter(words)
            .find(roomy)
            .or_else(|| free.iter().find(roomy))
            .copied()
            .unwrap_or(first);
        let line: Vec<&Position> = free.iter().filter(|p| p.y == at.y).collect();
        out.push(Target {
            key,
            rect: *rect,
            at,
            // The middle of the row: its first cells may be a control (a
            // tree's arrow).
            click: line.get(line.len() / 2).map_or(at, |p| **p),
            hit: hit.clone(),
            name: match (named_by, press) {
                (Some(n), _) if !n.label.text.is_empty() => n.label.clone(),
                (_, Some(a)) => caption(buf, *rect, at.y)
                    .map_or_else(|| TreeText::hexe(a.title()), TreeText::target),
                _ => TreeText::hexe(if is_row { "Row" } else { "Pane" }),
            },
            node: node.map(|n| n.id),
            landing,
            row: is_row
                || node
                    .is_some_and(|n| matches!(n.role, Role::Row | Role::ListItem | Role::TreeItem)),
        });
    }
    out.sort_by_key(|t| (t.at.y, t.at.x));
    out
}

/// `n` labels, prefix-free: one letter while they last, then two. As many
/// single letters as possible, the best keys first.
pub fn labels(n: usize) -> Vec<String> {
    let len = LETTERS.len();
    // `pairs` letters start two-letter labels, the rest stand alone.
    let pairs = (0..=len).find(|p| (len - p) + p * len >= n).unwrap_or(len);
    let (single, first) = LETTERS.split_at(len - pairs);
    single
        .iter()
        .map(char::to_string)
        .chain(
            first
                .iter()
                .flat_map(|a| LETTERS.iter().map(move |b| format!("{a}{b}"))),
        )
        .take(n)
        .collect()
}

/// Gives each target a label. Panes, tabs and fields take the short ones
/// first, then buttons, then rows; a one-cell control comes before all.
fn assign(targets: Vec<Target>) -> Vec<Labelled> {
    let rank = |t: &Target| match &t.landing {
        _ if t.rect.width == 1 => 0u8,
        _ if t.row => 3,
        Landing::Hold(_) => 2,
        _ => 1,
    };
    let mut order: Vec<usize> = (0..targets.len()).collect();
    order.sort_by_key(|i| targets.get(*i).map(rank));
    let mut names: Vec<Option<String>> = vec![None; targets.len()];
    for (i, label) in order.into_iter().zip(labels(targets.len())) {
        if let Some(slot) = names.get_mut(i) {
            *slot = Some(label);
        }
    }
    targets
        .into_iter()
        .zip(names)
        .filter_map(|(target, label)| {
            Some(Labelled {
                target,
                label: label?,
            })
        })
        .collect()
}

/// What this frame shows for `jump`: the labels (the ones already given,
/// or new ones for [`Jump::Asked`]), or the held button; `None` when the
/// screen is no longer the one they were given for.
fn follow(jump: &Jump, now: Vec<Target>, over: usize) -> Option<Jump> {
    match jump {
        Jump::Asked => Some(Jump::Pick {
            shown: assign(now),
            typed: None,
            windows: over,
        }),
        Jump::Pick {
            shown,
            typed,
            windows,
        } => {
            let fixed = |l: &&Labelled| !l.target.row;
            let there = |l: &&Labelled| now.iter().any(|t| t.key == l.target.key);
            let had = shown.iter().filter(fixed).count();
            let kept = shown.iter().filter(fixed).filter(there).count();
            if over != *windows || kept * 2 < had {
                return None;
            }
            Some(Jump::Pick {
                shown: now
                    .into_iter()
                    .filter_map(|target| {
                        let old = shown.iter().find(|l| l.target.key == target.key)?;
                        let label = old.label.clone();
                        Some(Labelled { target, label })
                    })
                    .collect(),
                typed: *typed,
                windows: over,
            })
        }
        Jump::Held(held) => now
            .into_iter()
            .find(|t| t.key == held.key)
            .map(|t| Jump::Held(Box::new(t))),
        Jump::Lost(until) => Some(Jump::Lost(*until)),
    }
}

/// `Status "Jump"` (`#jump`) for the window's tree while the mode is on:
/// each label a `ListItem` named by its letters, its value the place it
/// goes to; or the held button. The keys are the mode's own, so no node
/// offers an action (nothing here is for agents to run).
pub fn node(jump: &Jump) -> Option<NodeSpec> {
    let item = |i: usize, label: String, target: &Target| {
        NodeSpec::new(
            NodeKey::Ordinal(u32::try_from(i).unwrap_or(u32::MAX)),
            Role::ListItem,
            TreeText::hexe(label),
        )
        .value(target.name.clone())
    };
    let (value, items) = match jump {
        Jump::Asked | Jump::Lost(_) => return None,
        Jump::Pick { shown, .. } => (
            "Type a label",
            shown
                .iter()
                .enumerate()
                .map(|(i, l)| item(i, l.label.clone(), &l.target))
                .collect(),
        ),
        Jump::Held(t) => ("Holds a button", vec![item(0, "Enter".to_owned(), t)]),
    };
    let mut node = NodeSpec::new(NodeKey::slot("jump"), Role::Status, TreeText::hexe("Jump"))
        .value(TreeText::hexe(value));
    node.children = items;
    Some(node)
}

/// The screen without the status line, whose hints are no places.
fn body(frame: &Frame) -> Rect {
    let screen = frame.area();
    Rect {
        height: screen.height.saturating_sub(1),
        ..screen
    }
}

/// The places on the frame while jump mode is on. A row is known by its
/// text, so this reads the frame before an effect moves or fades anything.
pub fn places(state: &AppState, hits: &HitMap, frame: &mut Frame) -> Option<Vec<Target>> {
    match state.jump {
        None | Some(Jump::Lost(_)) => None,
        Some(_) => {
            let view = state.window_view();
            let area = body(frame);
            Some(targets(hits, view.as_ref(), area, frame.buffer_mut()))
        }
    }
}

/// Draws jump mode over the finished frame, whose places are `now`, and
/// hands what it drew to `hits`. Pure: the state learns of it in
/// [`AppState::drawn`].
pub fn render(state: &AppState, now: Vec<Target>, frame: &mut Frame, hits: &mut HitMap) {
    let Some(jump) = state.jump.as_ref().filter(|j| !matches!(j, Jump::Lost(_))) else {
        return;
    };
    let theme = &state.theme;
    let status = crate::ui::status_bar::row(state, frame.area());
    let area = body(frame);
    let Some(next) = follow(jump, now, hits.windows()) else {
        hits.jump = Some(None);
        return;
    };
    let labels = state.labeler();
    let key = |a: &Action| labels.primary_compact(a, &[]).unwrap_or_default();
    match &next {
        Jump::Pick { shown, typed, .. } => {
            fade(hits, area, theme, frame.buffer_mut());
            for l in shown {
                let rest = match typed {
                    Some(c) => l.label.strip_prefix(*c).unwrap_or_default(),
                    None => l.label.as_str(),
                };
                let at = l.target.at;
                let room = usize::from(area.right().saturating_sub(at.x));
                frame
                    .buffer_mut()
                    .set_stringn(at.x, at.y, rest, room, theme.active_tab());
            }
            let typed = typed.map(String::from).unwrap_or_default();
            let left = if shown.is_empty() {
                " Jump: nothing here to go to ".to_owned()
            } else {
                format!(" Jump: type a label {typed}")
            };
            let hints = [(key(&Action::Cancel), "cancel", JumpCmd::End)];
            let end = bar(theme, status, &left, &hints, frame.buffer_mut(), hits);
            // The caret stands after what was typed, not in a field the
            // keys do not reach.
            frame.set_cursor_position((end, status.y));
        }
        Jump::Held(t) => {
            let buf = frame.buffer_mut();
            let row = Rect {
                y: t.at.y,
                height: 1,
                ..t.rect
            }
            .intersection(area);
            // In the first cell where that is empty: no letter is lost.
            let room = buf
                .cell(row.as_position())
                .is_some_and(|c| c.symbol() == " ");
            buf.set_style(row, ratatui::style::Style::reset());
            buf.set_style(row, theme.active_tab());
            if room && row.width > 2 {
                buf.set_stringn(row.x, row.y, "▸", 1, theme.active_tab());
            }
            let name = crate::tree::escape_untrusted(&t.name.text);
            let left = format!(" {}", crate::ui::ellipsize(&name, status.width / 2));
            let hints = [
                (key(&Action::Confirm), "press", JumpCmd::Press),
                (key(&Action::Cancel), "leave", JumpCmd::End),
            ];
            bar(theme, status, &left, &hints, buf, hits);
        }
        Jump::Asked | Jump::Lost(_) => {}
    }
    hits.jump = Some(Some(next));
}

/// Fades everything in `area` but the pictures (their cells carry the
/// picture's id as a colour), so the labels are the only marked cells: no
/// bold, no reverse, one muted text colour.
fn fade(hits: &HitMap, area: Rect, theme: &Theme, buf: &mut Buffer) {
    for p in area.positions() {
        if hits.images().iter().any(|i| i.rect.contains(p)) {
            continue;
        }
        if let Some(c) = buf.cell_mut(p) {
            // Lines and bars stay as quiet as they are: in the text's colour
            // a frame would be louder than the labels.
            let st = match c.symbol().chars().next() {
                Some('\u{2580}'..='\u{259f}') => continue,
                Some('\u{2500}'..='\u{257f}') => theme.backdrop(c.style()),
                _ => theme.backdrop(c.style()).fg(theme.text_muted),
            };
            let plain = c.bg == theme.bg || c.bg == theme.surface || theme.reverse_states();
            c.set_style(if plain { st } else { st.bg(theme.bg) });
        }
    }
}

/// The mode's own status line over `row`: what is going on, and its keys
/// at the right, each a button. Returns the column after `left`.
fn bar(
    theme: &Theme,
    row: Rect,
    left: &str,
    hints: &[(String, &str, JumpCmd)],
    buf: &mut Buffer,
    hits: &mut HitMap,
) -> u16 {
    use ratatui::style::Style;
    let base = Style::reset().fg(theme.text).bg(theme.surface);
    for p in row.positions() {
        if let Some(c) = buf.cell_mut(p) {
            c.reset();
            c.set_style(base);
        }
    }
    let press = |cmd| HitTarget::Button(Box::new(Action::Jump(cmd)));
    hits.push(row, press(JumpCmd::End));
    let accent = base.patch(theme.accented());
    let (end, _) = buf.set_stringn(row.x, row.y, left, usize::from(row.width), accent);
    let mut right = row.right().saturating_sub(1);
    for (key, verb, cmd) in hints.iter().rev() {
        let width = crate::ui::width(key) + 1 + crate::ui::width(verb);
        let Some(x) = right.checked_sub(width).filter(|x| *x > end + 1) else {
            break;
        };
        let (after, _) = buf.set_stringn(
            x,
            row.y,
            key,
            usize::from(width),
            base.patch(theme.key_label()),
        );
        buf.set_stringn(after + 1, row.y, *verb, usize::from(width), base);
        hits.push(Rect::new(x, row.y, width, 1), press(*cmd));
        right = x.saturating_sub(3);
        if x >= 2 && (key, verb) != (&hints[0].0, &hints[0].1) {
            buf.set_stringn(x - 2, row.y, "·", 1, base.fg(theme.border));
        }
    }
    end.min(row.right().saturating_sub(1))
}

#[cfg(test)]
mod tests;
