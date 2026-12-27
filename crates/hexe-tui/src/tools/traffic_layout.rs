//! The Traffic layout choice (playtest E3, `docs/ux/proxy-history.md` §14):
//! where the exchange goes beside the Traffic list (Traffic › proxy and
//! Traffic › all alike), and the list/exchange divider of every form.
//!
//! `[ui] traffic_layout` picks one of three layouts:
//!
//! | layout | under 100 cells | from 100 cells |
//! |---|---|---|
//! | `auto` (default) | the list; `v` peeks under it | list │ exchange |
//! | `side` | list │ exchange | list │ exchange |
//! | `bottom` | list over the pair | list over the pair |
//!
//! The **pair** is the exchange under the list: request │ response (stacked
//! under 80 cells, as an opened exchange), each pane its own rule, focusable
//! like the exchange column. The **peek** stays the read-only brief under
//! the list. Every form has one list/exchange divider (boundary 0): the `│`
//! beside the exchange column, the peek's rule, the pair's top rule. The
//! stacked forms share one height ([`TrafficLens::rows_pct`], the list's
//! share of the body), saved as the fourth number of `[layout.<tool>]
//! ratio`; the side form keeps its list ratio (the third).
//!
//! The module also builds the layout's slice of the semantic tree
//! ([`build`], rule 10): the lens, the layout split with its actions, the
//! list region, the divider and the exchange region. ST5: the list's table
//! and the exchange's message views hang under them
//! ([`crate::tools::traffic_view`], [`attach`]), and the whole lens is drawn
//! from the tree.
//!
//! [`TrafficLens::rows_pct`]: crate::tools::peek::TrafficLens::rows_pct

use std::borrow::Cow;

use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, NodeAction, NodeId, NodeKey, NodeSpec,
    NodeState, Role, TreeText,
};
use ratatui::layout::Rect;

use crate::action::Action;
use crate::hit::HitMap;
use crate::shell::levels::Level;
use crate::shell::quick_menu::ShellCmd;
use crate::tools::peek::{self, LensRects, TrafficLens};
use crate::ui::roles::Part;

/// `[ui] traffic_layout`: where the exchange goes beside the Traffic list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum TrafficLayout {
    /// By width: the exchange column from 100 cells, the peek under them.
    #[default]
    Auto,
    /// List │ exchange at every width.
    Side,
    /// The list on top, the request/response pair under it.
    Bottom,
}

/// The accepted `[ui] traffic_layout` spellings, for messages.
pub const LAYOUT_VALUES: &str = r#""auto", "side" or "bottom""#;

impl TrafficLayout {
    /// Every layout, in the order [`Self::next`] walks them.
    pub const ALL: [Self; 3] = [Self::Auto, Self::Side, Self::Bottom];

    /// Parses a `[ui] traffic_layout` value; `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "side" => Some(Self::Side),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }

    /// The config value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Side => "side",
            Self::Bottom => "bottom",
        }
    }

    /// The words a toast and the tree use.
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Side => "side by side",
            Self::Bottom => "pair at the bottom",
        }
    }

    /// The layout after this one (auto → side → bottom → auto).
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Side,
            Self::Side => Self::Bottom,
            Self::Bottom => Self::Auto,
        }
    }

    /// The form this layout takes at width `level`.
    #[cfg(test)]
    pub fn form(self, level: Level) -> Form {
        self.form_beside(level, false)
    }

    /// [`Self::form`] with the Traffic page on the left bar (`page`): under
    /// 150 cells three columns would starve the list, so `auto` puts the
    /// pair under it.
    pub fn form_beside(self, level: Level, page: bool) -> Form {
        match self {
            Self::Auto if page && level == Level::Two => Form::Bottom,
            Self::Auto if level.has_exchange() => Form::Side,
            Self::Auto => Form::Peek,
            Self::Side => Form::Side,
            Self::Bottom => Form::Bottom,
        }
    }

    /// The shell command that sets it (`traffic.layout_*`).
    pub fn action(self) -> Action {
        Action::Shell(ShellCmd::TrafficLayout(Some(self)))
    }
}

/// What a layout draws at one width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// The list alone; the peek under it while open.
    Peek,
    /// List │ exchange column (request above response).
    Side,
    /// The list over the request/response pair.
    Bottom,
}

impl Form {
    /// The words the tree's layout value uses.
    pub fn label(self) -> &'static str {
        match self {
            Self::Peek => "peek",
            Self::Side => "side by side",
            Self::Bottom => "pair at the bottom",
        }
    }
}

/// Fewest rows the lower part keeps (peek or pair, its rule included).
pub const LOWER_MIN: u16 = peek::MIN_ROWS + 1;

/// The level a side form lays its columns out at: under 100 cells it
/// takes the two-column widths (narrower than the column minimums allow,
/// [`side_columns`] has its own).
pub fn side_level(level: Level) -> Level {
    if level == Level::One {
        Level::Two
    } else {
        level
    }
}

/// Fewest cells each column keeps in a side form narrower than
/// [`crate::shell::levels::LIST_MIN`] + 1 + [`crate::shell::levels::EXCHANGE_MIN`]
/// (the `side` layout under 81 cells): the list keeps its method and a
/// short path, the exchange a request line.
pub const NARROW_COL_MIN: u16 = 20;

/// True when `cols` cells hold both column minimums and the separator.
fn wide_enough(cols: u16) -> bool {
    use crate::shell::levels::{EXCHANGE_MIN, LIST_MIN};
    cols.saturating_sub(1).saturating_sub(EXCHANGE_MIN) >= LIST_MIN
}

/// The list's width in a narrow side form `cols` cells wide: half by
/// default, else `pct` of `cols`, each column keeping [`NARROW_COL_MIN`]
/// (halved when even that does not fit).
fn narrow_list(cols: u16, pct: Option<u16>) -> u16 {
    let half = cols.saturating_sub(1) / 2;
    let ceil = cols.saturating_sub(1).saturating_sub(NARROW_COL_MIN);
    if ceil < NARROW_COL_MIN {
        return half;
    }
    let want = pct.map_or(half, |p| {
        u16::try_from((u32::from(cols) * u32::from(p.min(100)) + 50) / 100).unwrap_or(half)
    });
    want.clamp(NARROW_COL_MIN, ceil)
}

/// The list column and the exchange column of a side form in `body` at
/// width level `level` (the exchange after the `│` cell).
pub fn side_columns(level: Level, body: Rect, pct: Option<u16>) -> (Rect, Rect) {
    if wide_enough(body.width) || body.width < 3 {
        return crate::shell::levels::columns(side_level(level), body, pct);
    }
    let list = narrow_list(body.width, pct);
    (
        Rect {
            width: list,
            ..body
        },
        Rect {
            x: body.x.saturating_add(list).saturating_add(1),
            width: body.width.saturating_sub(list).saturating_sub(1),
            ..body
        },
    )
}

/// The ratio after moving a side form's `│` `delta` cells in `cols` cells.
pub fn side_resize(level: Level, cols: u16, pct: Option<u16>, delta: i32) -> u16 {
    if wide_enough(cols) {
        return crate::shell::levels::resize(side_level(level), cols, pct, delta);
    }
    let now = i32::from(narrow_list(cols, pct));
    let want = u16::try_from((now + delta).max(0)).unwrap_or(u16::MAX);
    let ceil = cols.saturating_sub(1).saturating_sub(NARROW_COL_MIN);
    let list = if ceil < NARROW_COL_MIN {
        cols.saturating_sub(1) / 2
    } else {
        want.clamp(NARROW_COL_MIN, ceil)
    };
    crate::shell::levels::pct_of(list, cols)
}

/// The list's rows in a stacked form `form` over a body `h` rows tall, from
/// the user's share `pct` (percent of `h`), else the form's default: the
/// peek's (at most [`peek::MAX_ROWS`] content rows, U4) or half for the
/// pair. Clamped so the list keeps [`peek::LIST_MIN`] rows and the lower
/// part [`LOWER_MIN`]; `None` when `h` has no room for both.
pub fn list_rows(h: u16, form: Form, pct: Option<u16>) -> Option<u16> {
    let floor = peek::LIST_MIN;
    let ceil = h.checked_sub(LOWER_MIN)?;
    if ceil < floor {
        return None;
    }
    let want = match pct {
        Some(p) => rows_of(h, p),
        None if form == Form::Peek => {
            let n = peek::content_rows(h)?;
            h.saturating_sub(n + 1)
        }
        None => h - h / 2,
    };
    Some(want.clamp(floor, ceil))
}

/// `pct` percent of `h` rows, rounded.
fn rows_of(h: u16, pct: u16) -> u16 {
    u16::try_from((u32::from(h) * u32::from(pct.min(100)) + 50) / 100).unwrap_or(h)
}

/// The list and the lower part in `body` for stacked form `form`; `None`
/// when they do not both fit.
pub fn stack(body: Rect, form: Form, pct: Option<u16>) -> Option<(Rect, Rect)> {
    let rows = list_rows(body.height, form, pct)?;
    let list = Rect {
        height: rows,
        ..body
    };
    let lower = Rect {
        y: body.y + rows,
        height: body.height - rows,
        ..body
    };
    Some((list, lower))
}

/// The share after moving the stacked divider `delta` rows in a body `h`
/// rows tall whose list has `rows` rows now (clamped; a move never rounds
/// back to where it started). `None` when the body is too short.
pub fn resize_rows(h: u16, form: Form, pct: Option<u16>, delta: i32) -> Option<u16> {
    if h == 0 {
        return None;
    }
    let now = list_rows(h, form, pct)?;
    let want = (i32::from(now) + delta).clamp(0, i32::from(h));
    let want = u16::try_from(want).unwrap_or(now);
    let ceil = h.saturating_sub(LOWER_MIN);
    let want = want.clamp(peek::LIST_MIN, ceil.max(peek::LIST_MIN));
    let target = (u32::from(want) * 100 + u32::from(h) / 2) / u32::from(h);
    let target = u16::try_from(target.clamp(1, 99)).unwrap_or(50);
    if want == now && pct.is_some() {
        // At a minimum: nothing moves, the share stays what it was.
        return pct;
    }
    // The share whose row count is nearest `want` on the side it moved to
    // (over 100 rows a percent is more than a row, under it some counts
    // have no percent of their own), the nearest percent on a tie; at a
    // minimum from the default, one that keeps the rows.
    (1..=99u16)
        .filter_map(|p| {
            let rows = list_rows(h, form, Some(p))?;
            let moved = match want.cmp(&now) {
                std::cmp::Ordering::Greater => rows > now,
                std::cmp::Ordering::Less => rows < now,
                std::cmp::Ordering::Equal => rows == now,
            };
            moved.then_some((rows.abs_diff(want), p.abs_diff(target), p))
        })
        .min()
        .map(|(_, _, p)| p)
        .or(Some(target))
}

/// A persisted stacked share (`[layout.<tool>] ratio`'s fourth number):
/// 1–99 %, else the form's default (`0` is written for the default).
pub fn rows_pct(p: u16) -> Option<u16> {
    (1..=99).contains(&p).then_some(p)
}

/// The divider's value in the tree: the list's share in the form drawn.
fn divider_value(t: &TrafficLens, r: &LensRects) -> String {
    let user = match t.form() {
        Form::Side => t.list_pct,
        Form::Peek | Form::Bottom => t.rows_pct,
    };
    let lower = r.peek.or(r.below);
    let drawn = match (r.column, lower) {
        (Some(c), _) => Some(crate::shell::levels::pct_of(
            r.list.width,
            r.list.width.saturating_add(1).saturating_add(c.width),
        )),
        (None, Some(l)) => Some(crate::shell::levels::pct_of(
            r.list.height,
            r.list.height.saturating_add(l.height),
        )),
        _ => None,
    };
    match (drawn, user) {
        (Some(p), Some(_)) => format!("{p}%"),
        (Some(p), None) => format!("{p}% · default"),
        (None, _) => "not drawn".to_owned(),
    }
}

/// What the tree builder reads besides the lens state.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TreeCx {
    /// The view's name in the lens (`proxy`, `all`).
    pub view: &'static str,
    /// The keymap context of the tool.
    pub context: crate::keymap::Context,
    /// The list has the keys (and focus is drawn).
    pub list_focused: bool,
    /// An exchange pane has the keys (and focus is drawn).
    pub exchange_focused: bool,
    /// The frame's width level (`None`: the one the lens last saw). A
    /// frame passes its own: the lens learns the level after drawing.
    pub level: Option<crate::shell::levels::Level>,
    /// The frame draws the Traffic page on the left bar (read with
    /// [`Self::level`]).
    pub page: bool,
}

/// Ids the renderer places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ids {
    /// The list.
    pub list: NodeId,
    /// The list/exchange divider.
    pub divider: NodeId,
    /// The exchange region (column, pair, peek or opened exchange).
    pub exchange: NodeId,
}

/// One frame's Traffic layout tree and its side table.
#[derive(Debug, Clone)]
pub(crate) struct LayoutTree {
    /// The tree (the window root). Read by the tree snapshots today; the
    /// tree export reads it once Traffic's lists and panes are ported
    /// (Phase ST), the renderer already takes its ids from it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub spec: NodeSpec,
    /// Every node action and the [`Action`] it resolves to (ST3's
    /// dispatcher reads it; tests check every action resolves).
    #[allow(dead_code)]
    pub resolve: Vec<(NodeId, ActionName, Action)>,
    /// Ids the renderer needs.
    pub ids: Ids,
}

impl LayoutTree {
    /// The action node `id` offers as `name`, if it does.
    #[allow(dead_code)] // ST3's dispatcher; tests
    pub(crate) fn resolve(&self, id: NodeId, name: &str) -> Option<&Action> {
        self.resolve
            .iter()
            .find(|(n, a, _)| *n == id && a.as_str() == name)
            .map(|(_, _, act)| act)
    }
}

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

/// The Traffic layout's tree: `t` laid out as `r` (a frame), or from the
/// state alone (`None`: the dispatcher; nothing hidden by layout).
pub(crate) fn build(t: &TrafficLens, r: Option<&LensRects>, cx: &TreeCx) -> LayoutTree {
    let mut resolve = Vec::new();
    let mut act = |id: NodeId, action: Action, kind: ActionKind| -> NodeAction {
        let name = action.id();
        resolve.push((id, ActionName::new(name), action.clone()));
        // Layout and divider changes are saved to config.toml: never an
        // agent's (§12).
        NodeAction::new(name, action.title(), kind).agent(AgentExposure::Never)
    };
    let root_key = slot("root");
    let root = NodeId::root(&root_key);
    let lens_id = root.child(&slot("traffic"));
    let split_id = lens_id.child(&slot("layout"));
    let list_id = split_id.child(&slot("list"));
    let divider_id = split_id.child(&slot("divider"));
    let exchange_id = split_id.child(&slot("exchange"));
    let form = cx
        .level
        .map_or_else(|| t.form(), |l| t.layout.form_beside(l, cx.page));
    let value = match t.layout {
        crate::tools::traffic_layout::TrafficLayout::Auto => format!("auto · {}", form.label()),
        other => other.label().to_owned(),
    };
    let mut split = NodeSpec::new(
        slot("layout"),
        Role::Split,
        TreeText::hexe("Traffic layout"),
    )
    .value(TreeText::hexe(value))
    .action(act(
        split_id,
        Action::Shell(ShellCmd::TrafficLayout(None)),
        ActionKind::Secondary,
    ));
    for l in TrafficLayout::ALL {
        split = split.action(act(split_id, l.action(), ActionKind::Secondary));
    }
    // The list region never takes the focus mark itself: its table or a
    // row does (ST5), so the region is focusable only.
    let mut list_state = NodeState::FOCUSABLE;
    if r.is_some_and(|r| r.list.area() == 0) && !cx.list_focused {
        list_state |= NodeState::HIDDEN;
    }
    split = split.child(
        NodeSpec::new(slot("list"), Role::Region, TreeText::hexe("Traffic list"))
            .state(list_state)
            .context(ContextName::new(crate::keymap::Context::History.name())),
    );
    let gutter = !t.exchange
        && match r {
            Some(r) => r.column.is_some() || r.below.is_some() || r.peek.is_some(),
            None => form != Form::Peek || t.peek.open,
        };
    let mut divider = NodeSpec::new(slot("divider"), Role::Splitter, TreeText::hexe("Divider"))
        .value(TreeText::hexe(match r {
            Some(r) => divider_value(t, r),
            None => default_divider(t),
        }));
    if !gutter {
        divider = divider.state(NodeState::HIDDEN);
    }
    divider = divider
        .action(act(
            divider_id,
            Action::Shell(ShellCmd::ResizePanes),
            ActionKind::Secondary,
        ))
        .action(act(divider_id, Action::PaneGrow, ActionKind::Secondary))
        .action(act(divider_id, Action::PaneShrink, ActionKind::Secondary));
    split = split.child(divider);
    let peek = match r {
        Some(r) => r.peek.is_some(),
        None => form == Form::Peek && t.peek.open,
    };
    // A message view, not the region, takes the focus mark (ST5).
    let (label, mut state) = if t.exchange {
        ("Exchange", NodeState::FOCUSABLE | NodeState::EXPANDED)
    } else if peek {
        // The peek never takes focus; it shows the brief, read-only.
        ("Peek", NodeState::READ_ONLY)
    } else {
        ("Exchange", NodeState::FOCUSABLE)
    };
    let shown = match r {
        Some(r) => t.exchange || r.column.is_some() || r.below.is_some() || r.peek.is_some(),
        None => t.exchange || form != Form::Peek || t.peek.open,
    };
    if !shown && !cx.exchange_focused {
        state |= NodeState::HIDDEN;
    }
    let mut exchange =
        NodeSpec::new(slot("exchange"), Role::Region, TreeText::hexe(label)).state(state);
    if form == Form::Peek && !t.exchange {
        exchange = exchange.action(act(
            exchange_id,
            Action::View(crate::action::ViewCmd::Peek),
            ActionKind::Secondary,
        ));
    }
    split = split.child(exchange);
    let lens = NodeSpec::new(
        slot("traffic"),
        Role::Lens(Cow::Borrowed("traffic")),
        TreeText::hexe("Traffic"),
    )
    .value(TreeText::hexe(cx.view))
    .context(ContextName::new(cx.context.name()))
    .child(split);
    let spec = NodeSpec::new(root_key, Role::Window, TreeText::hexe("HEXE")).child(lens);
    LayoutTree {
        spec,
        resolve,
        ids: Ids {
            list: list_id,
            divider: divider_id,
            exchange: exchange_id,
        },
    }
}

/// Hangs the list's `table` under the list region and the exchange's
/// message views `messages` under the exchange region of `spec` (the
/// window root [`build`] returned).
pub(crate) fn attach(spec: &mut NodeSpec, table: NodeSpec, messages: Vec<NodeSpec>) {
    let Some(split) = spec
        .children
        .first_mut()
        .and_then(|lens| lens.children.first_mut())
    else {
        return;
    };
    for part in &mut split.children {
        if part.key == slot("list") {
            part.children.push(table.clone());
        } else if part.key == slot("exchange") {
            part.children.extend(messages.iter().cloned());
        }
    }
}

/// The divider's value from the state alone: the user's share, else the
/// form's default.
fn default_divider(t: &TrafficLens) -> String {
    let user = match t.form() {
        Form::Side => t.list_pct,
        Form::Peek | Form::Bottom => t.rows_pct,
    };
    match user {
        Some(p) => format!("{p}%"),
        None => "default".to_owned(),
    }
}

/// Records the layout tree's nodes in the layout map: the list, the
/// divider (each gutter rect) and the exchange region as drawn in `r`.
pub(crate) fn place(hits: &mut HitMap, ids: &Ids, r: &LensRects, gutters: &[(usize, Rect)]) {
    hits.place(r.list, ids.list, Part::Body);
    for (b, g) in gutters {
        if *b == 0 {
            hits.place(*g, ids.divider, Part::Divider);
        }
    }
    let exchange = r.column.or(r.below).or(r.peek).unwrap_or_else(|| {
        let (a, b) = (r.request, r.response);
        if a.area() == 0 {
            b
        } else {
            a.union(b)
        }
    });
    hits.place(exchange, ids.exchange, Part::Body);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_parse_and_walk() {
        for l in TrafficLayout::ALL {
            assert_eq!(TrafficLayout::parse(l.as_str()), Some(l));
        }
        assert_eq!(TrafficLayout::parse("stacked"), None);
        assert_eq!(TrafficLayout::parse("Auto"), None);
        assert_eq!(TrafficLayout::Auto.next(), TrafficLayout::Side);
        assert_eq!(TrafficLayout::Bottom.next(), TrafficLayout::Auto);
        assert_eq!(TrafficLayout::default(), TrafficLayout::Auto);
    }

    #[test]
    fn auto_is_todays_behaviour_by_width() {
        assert_eq!(TrafficLayout::Auto.form(Level::One), Form::Peek);
        assert_eq!(TrafficLayout::Auto.form(Level::Two), Form::Side);
        assert_eq!(TrafficLayout::Auto.form(Level::Three), Form::Side);
        for level in [Level::One, Level::Two, Level::Three] {
            assert_eq!(TrafficLayout::Side.form(level), Form::Side);
            assert_eq!(TrafficLayout::Bottom.form(level), Form::Bottom);
        }
    }

    #[test]
    fn the_peeks_default_height_is_unchanged() {
        // 22 body rows → the list keeps 10 (header + 9), the peek 12.
        assert_eq!(list_rows(22, Form::Peek, None), Some(10));
        // 60×16: 14 → 8 content rows, the list keeps 5.
        assert_eq!(list_rows(14, Form::Peek, None), Some(5));
        assert_eq!(list_rows(8, Form::Peek, None), None, "too short");
        for h in 9..=200u16 {
            let n = peek::content_rows(h).map(|n| h - n - 1);
            assert_eq!(list_rows(h, Form::Peek, None), n, "{h}");
        }
    }

    #[test]
    fn the_pair_splits_the_body_in_half() {
        assert_eq!(list_rows(22, Form::Bottom, None), Some(11));
        assert_eq!(list_rows(43, Form::Bottom, None), Some(22));
        assert_eq!(list_rows(9, Form::Bottom, None), Some(5));
        assert_eq!(list_rows(8, Form::Bottom, None), None);
    }

    #[test]
    fn a_user_share_is_clamped_to_both_minimums() {
        for h in 9..=200u16 {
            for p in [0, 1, 5, 50, 95, 99, 100, 500] {
                for form in [Form::Peek, Form::Bottom] {
                    let rows = list_rows(h, form, Some(p)).unwrap_or(0);
                    assert!(rows >= peek::LIST_MIN, "{h} {p}: {rows}");
                    assert!(h - rows >= LOWER_MIN, "{h} {p}: {rows}");
                }
            }
        }
    }

    /// The side form under 81 cells: half by default, a ratio moves the
    /// `│` cell by cell, each column keeps 20 cells.
    #[test]
    fn the_narrow_side_form_resizes() {
        let body = Rect::new(0, 1, 80, 21);
        let (list, col) = side_columns(Level::One, body, None);
        assert_eq!((list.width, col.x, col.width), (39, 40, 40));
        let mut pct = None;
        for want in [41u16, 43, 45] {
            let p = side_resize(Level::One, 80, pct, 2);
            pct = Some(p);
            assert_eq!(side_columns(Level::One, body, pct).0.width, want);
        }
        let p = side_resize(Level::One, 80, pct, 200);
        assert_eq!(side_columns(Level::One, body, Some(p)).0.width, 59);
        let p = side_resize(Level::One, 80, Some(p), -200);
        assert_eq!(side_columns(Level::One, body, Some(p)).0.width, 20);
        // Too narrow even for that: halves.
        let (list, col) = side_columns(Level::One, Rect::new(0, 0, 30, 5), Some(90));
        assert_eq!((list.width, col.width), (14, 15));
        // From 81 cells the shared column rule holds.
        let wide = Rect::new(0, 0, 120, 5);
        assert_eq!(
            side_columns(Level::Two, wide, None),
            crate::shell::levels::columns(Level::Two, wide, None)
        );
    }

    #[test]
    fn a_move_always_moves_until_a_minimum() {
        for h in [9u16, 22, 43, 120, 300] {
            for form in [Form::Peek, Form::Bottom] {
                let mut pct = None;
                let mut rows = list_rows(h, form, pct).unwrap_or(0);
                // Down to the floor one row at a time.
                while rows > peek::LIST_MIN {
                    pct = resize_rows(h, form, pct, -1);
                    let next = list_rows(h, form, pct).unwrap_or(0);
                    assert!(next < rows, "{h} {form:?}: stuck at {rows}");
                    rows = next;
                }
                // At the floor a move up stays there.
                let at = resize_rows(h, form, pct, -3);
                assert_eq!(list_rows(h, form, at), Some(peek::LIST_MIN));
                // Up to the ceiling.
                while rows < h - LOWER_MIN {
                    pct = resize_rows(h, form, pct, 1);
                    let next = list_rows(h, form, pct).unwrap_or(0);
                    assert!(next > rows, "{h} {form:?}: stuck at {rows}");
                    rows = next;
                }
            }
        }
        assert_eq!(resize_rows(8, Form::Peek, None, 1), None);
        assert_eq!(resize_rows(0, Form::Bottom, None, 1), None);
    }

    #[test]
    fn a_persisted_share_is_one_to_99() {
        assert_eq!(rows_pct(0), None);
        assert_eq!(rows_pct(1), Some(1));
        assert_eq!(rows_pct(99), Some(99));
        assert_eq!(rows_pct(100), None);
    }

    #[test]
    fn stack_puts_the_lower_part_under_the_list() {
        let (list, lower) =
            stack(Rect::new(0, 1, 80, 22), Form::Bottom, Some(30)).unwrap_or_default();
        assert_eq!((list.y, list.height), (1, 7));
        assert_eq!((lower.y, lower.height), (8, 15));
        assert!(stack(Rect::new(0, 1, 80, 8), Form::Bottom, None).is_none());
    }
}
