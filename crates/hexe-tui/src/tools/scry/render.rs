//! Drawing Scry: the two item lists, the bar (compare buttons,
//! difference stepper, view chips, legend) and the two compared items,
//! from Scry's frame tree (ST5, [`super::tree`]). Pure: reads state,
//! writes the frame and places each click region as its node, and notes list and
//! editor geometry in the hit map (handed back through
//! `ToolView::on_layout`).

use hexe_core::compare::{ChangeKind, Mode};
use ratatui::layout::{Alignment, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use super::actions::ScryCmd;
use super::{Scry, Shown, DIFF1, LIST2, SLOT_ROWS, SLOT_UNIFIED};
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::scry::view::DiffLayout;
use crate::theme::Theme;
use crate::tools::lens_tree::Nodes;
use crate::tools::tab::TabId;
use crate::tools::transmuter::size_label;
use crate::tools::{
    fill_marked, note_gutters, pane_block, RenderCx, ToolView, MIN_PANE_ROWS, STACK_BELOW,
};
use crate::ui::roles::Part;
use crate::ui::{ellipsize, width};
use hexe_core::tree::NodeState;

use super::tree::{Ids, UNIFIED};

/// Where everything goes in the tool area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CmpLayout {
    /// The Item 1 and Item 2 lists.
    pub lists: [Rect; 2],
    /// The bar under them (zero height when there is no room).
    pub bar: Rect,
    /// The Item 1 and Item 2 diffs.
    pub diffs: [Rect; 2],
}

/// Smallest height a stacked half needs to clear its border and show a row.
const MIN_STACKED_HALF: u16 = 3;

/// Splits `r` into the Item 1 / Item 2 regions. Side by side when there is
/// room (the right half gets the odd cell); below [`STACK_BELOW`] columns a
/// request line cannot fit in half the width, so the pair stacks top over
/// bottom in the same order — the Cols→Rows rule every tool follows. A region
/// too short to stack (the lists row at the minimum terminal height) stays side
/// by side rather than collapsing each half to bare borders.
fn halves(r: Rect) -> [Rect; 2] {
    if r.width < STACK_BELOW && r.height >= 2 * MIN_STACKED_HALF {
        let top = r.height / 2;
        return [
            Rect { height: top, ..r },
            Rect {
                y: r.y.saturating_add(top),
                height: r.height.saturating_sub(top),
                ..r
            },
        ];
    }
    let left = r.width / 2;
    [
        Rect { width: left, ..r },
        Rect {
            x: r.x.saturating_add(left),
            width: r.width.saturating_sub(left),
            ..r
        },
    ]
}

/// Lays Scry out in `area`: lists on top (about a third, 5 to 12 rows by
/// default), the bar, then the diffs. `lists_override` is a resized lists-row
/// percentage (resizable split panes); `None` keeps the default formula.
pub fn layout(area: Rect, lists_override: Option<u16>) -> CmpLayout {
    layout_in(area, lists_override, crate::shell::Geometry::Flush)
}

/// [`layout`] for `shell`'s chrome: under the lens shell each right half
/// gives its first cell to the `│` separator.
pub fn layout_in(
    area: Rect,
    lists_override: Option<u16>,
    geo: crate::shell::Geometry,
) -> CmpLayout {
    let lists_h = match lists_override {
        Some(pct) => {
            let hi = area
                .height
                .saturating_sub(MIN_PANE_ROWS.saturating_add(1))
                .max(MIN_PANE_ROWS);
            (area.height.saturating_mul(pct) / 100).clamp(MIN_PANE_ROWS, hi)
        }
        None => (area.height.saturating_mul(35) / 100)
            .clamp(5, 12)
            .min(area.height),
    };
    let bar_h = u16::from(area.height > lists_h.saturating_add(1));
    let diff_h = area.height.saturating_sub(lists_h).saturating_sub(bar_h);
    let top = Rect {
        height: lists_h,
        ..area
    };
    let bar = Rect {
        y: area.y.saturating_add(lists_h),
        height: bar_h,
        ..area
    };
    let bottom = Rect {
        y: bar.y.saturating_add(bar_h),
        height: diff_h,
        ..area
    };
    let mut lists = halves(top);
    let mut diffs = halves(bottom);
    // Only side-by-side halves give a cell to the `│` separator; stacked
    // halves (below `STACK_BELOW`) keep the full width.
    for pair in [&mut lists, &mut diffs] {
        if pair[0].y == pair[1].y {
            geo.carve_cols(pair);
        }
    }
    CmpLayout { lists, bar, diffs }
}

/// A list or diff pane's content under the lens shell: one cell of left
/// padding, as every lens list/body pane (shell.md L5), so text does not
/// touch the screen edge or the `│` separator. Classic: unchanged (the
/// border is the padding).
fn lens_padded(inner: Rect, theme: &Theme) -> Rect {
    crate::tools::proxy::render::padded(inner, theme)
}

/// The lists/diffs resize gutter (boundary 0): a horizontal divider on the
/// lists row's bottom border, when both the lists and the diffs are drawn.
pub fn gutters(c: &Scry, area: Rect, geo: crate::shell::Geometry) -> Vec<(usize, Rect)> {
    let l = layout_in(area, c.lists_pct(), geo);
    let lists_h = l.lists.first().map_or(0, |r| r.height);
    let diff_h = l.diffs.first().map_or(0, |r| r.height);
    if lists_h == 0 || diff_h == 0 {
        return Vec::new();
    }
    // Classic: the lists' bottom border; lens (no bottom border): the
    // diffs' header rule.
    // The lists row ends where the bar starts (`l.bar.y`, also when the bar
    // has no height): with stacked halves `lists_h` is only Item 1's list.
    let y = if geo.is_drawn() {
        l.diffs.first().map_or(area.y, |r| r.y)
    } else {
        l.bar.y.saturating_sub(1)
    };
    vec![(0, Rect::new(area.x, y, area.width, 1))]
}

/// The cell a list row's menu opens at (below its marker), from the last
/// frame.
pub fn row_cell(c: &Scry, list: usize, row: Option<usize>) -> Option<Position> {
    let area = (*c.areas.get(list)?)?;
    let top = c.top.get(list).copied().unwrap_or(0);
    let off = u16::try_from(row?.checked_sub(top)?).ok()?;
    (off < area.height).then(|| Position::new(area.x.saturating_add(2), area.y + off))
}

/// How a bar piece looks (resolved against the theme when drawn).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Button,
    Active,
    Muted,
    Text,
    Danger,
    Ok,
    Warn,
    Kind(ChangeKind),
}

impl Look {
    fn style(self, theme: &Theme) -> Style {
        match self {
            Look::Button => Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
            Look::Active => theme.selected().add_modifier(Modifier::BOLD),
            Look::Muted => theme.muted(),
            Look::Text => Style::default().fg(theme.text),
            Look::Danger => Style::default()
                .fg(theme.danger)
                .add_modifier(Modifier::BOLD),
            Look::Ok => Style::default().fg(theme.ok),
            Look::Warn => Style::default().fg(theme.warn),
            Look::Kind(k) => theme.diff_mark(k, false, theme.base()),
        }
    }
}

/// One piece of the bar: its node key, text, look, action and whether it
/// is the one switched on.
pub(super) struct Seg {
    pub key: &'static str,
    pub text: String,
    look: Look,
    pub action: Option<Action>,
    pub on: bool,
}

impl Seg {
    fn new(key: &'static str, text: impl Into<String>, look: Look, action: Option<Action>) -> Self {
        Self {
            key,
            text: text.into(),
            look,
            action,
            on: look == Look::Active,
        }
    }
}

/// One bar group: its node key, its name and its pieces.
pub(super) struct BarGroup {
    pub key: &'static str,
    pub label: &'static str,
    pub segs: Vec<Seg>,
}

/// The bar's groups, in priority order (a group that does not fit whole is
/// left out). `_frame` is unused: the groups are the same for the
/// dispatcher's tree and the frame's.
pub(super) fn bar_groups(c: &Scry, _frame: Option<()>) -> Vec<BarGroup> {
    let shown_mode = c.shown.as_ref().map(|s| s.result.mode);
    let compare = [Mode::Words, Mode::Bytes].map(|m| {
        Seg::new(
            if m == Mode::Words { "words" } else { "bytes" },
            format!(" {} ", m.label()),
            if shown_mode == Some(m) {
                Look::Active
            } else {
                Look::Button
            },
            Some(Action::Scry(ScryCmd::Compare(m))),
        )
    });
    let mut groups = vec![BarGroup {
        key: "compare",
        label: "Compare",
        segs: std::iter::once(Seg::new("label", " Compare:", Look::Muted, None))
            .chain(compare)
            .collect(),
    }];
    let state = if c.pending.is_some() {
        vec![Seg::new("state", " Comparing… ", Look::Muted, None)]
    } else if c.failed.is_some() {
        vec![Seg::new("state", " Not compared ", Look::Danger, None)]
    } else if let Some(s) = &c.shown {
        let n = s.result.hunks.len();
        if n == 0 {
            vec![Seg::new("state", " Identical ", Look::Ok, None)]
        } else {
            let at = s.current.map_or(0, |i| i + 1);
            let mut v = vec![
                Seg::new(
                    "prev",
                    " ◂ ",
                    Look::Button,
                    Some(Action::Scry(ScryCmd::PrevDiff)),
                ),
                Seg::new("at", format!(" {at}/{n} "), Look::Text, None),
                Seg::new(
                    "next",
                    " ▸ ",
                    Look::Button,
                    Some(Action::Scry(ScryCmd::NextDiff)),
                ),
            ];
            // The current difference's kind: the selection band hides its
            // mark's fill (part of the stepper group, never shown alone).
            if let Some(h) = s.current.and_then(|i| s.result.hunks.get(i)) {
                v.push(Seg::new(
                    "kind",
                    format!(" {} ", h.kind.label()),
                    Look::Kind(h.kind),
                    None,
                ));
            }
            if s.result.coarse {
                v.push(Seg::new("coarse", " coarse ", Look::Warn, None));
            }
            v
        }
    } else {
        Vec::new()
    };
    if !state.is_empty() {
        groups.push(BarGroup {
            key: "differences",
            label: "Differences",
            segs: state,
        });
    }
    let cycle = Some(Action::Scry(ScryCmd::CycleView));
    groups.push(BarGroup {
        key: "view",
        label: "View",
        segs: vec![
            Seg::new(
                "text",
                " Text ",
                if c.hex { Look::Muted } else { Look::Active },
                c.hex.then(|| cycle.clone()).flatten(),
            ),
            Seg::new(
                "hex",
                " Hex ",
                if c.hex { Look::Active } else { Look::Muted },
                (!c.hex).then_some(cycle).flatten(),
            ),
        ],
    });
    groups.push(BarGroup {
        key: "legend",
        label: "Legend",
        segs: ChangeKind::ALL
            .into_iter()
            .map(|k| {
                Seg::new(
                    legend_key(k),
                    format!(" {} ", k.label()),
                    Look::Kind(k),
                    None,
                )
            })
            .collect(),
    });
    groups
}

/// A legend entry's node key.
fn legend_key(k: ChangeKind) -> &'static str {
    match k {
        ChangeKind::Modified => "modified",
        ChangeKind::Removed => "removed",
        ChangeKind::Added => "added",
    }
}

/// The keys of the bar groups that fit whole in `bar` (what [`render_bar`]
/// draws).
fn bar_fit(groups: &[BarGroup], bar: Rect) -> Vec<&'static str> {
    if bar.height == 0 || bar.width < 4 {
        return Vec::new();
    }
    let mut x = bar.x.saturating_add(1);
    let end = bar.right().saturating_sub(1);
    let mut out = Vec::new();
    for g in groups {
        let w: u16 = g.segs.iter().map(|s| width(&s.text)).sum();
        if x.saturating_add(w) > end {
            continue;
        }
        out.push(g.key);
        x = x.saturating_add(w).saturating_add(2);
    }
    out
}

/// Draws the bar into `bar`: the groups the frame's tree shows, each
/// control placed as its node.
fn render_bar(
    groups: &[BarGroup],
    nodes: &Nodes,
    bar: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if bar.height == 0 || bar.width < 4 {
        return;
    }
    let mut x = bar.x.saturating_add(1);
    for g in groups {
        let shown = nodes
            .tree()
            .get(Ids::bar().child(&hexe_core::tree::NodeKey::slot(g.key)))
            .is_some_and(|n| !n.state.contains(hexe_core::tree::NodeState::HIDDEN));
        if !shown {
            continue;
        }
        for seg in &g.segs {
            let w = width(&seg.text);
            let r = Rect::new(x, bar.y, w, 1);
            frame.render_widget(
                Paragraph::new(Span::styled(seg.text.clone(), seg.look.style(cx.theme))),
                r,
            );
            if seg.action.is_some() {
                nodes.place(hits, r, Ids::seg(g.key, seg.key));
            }
            x = x.saturating_add(w);
        }
        x = x.saturating_add(2);
    }
}

/// A node's drawn title: its value, else its label.
fn title_of(nodes: &Nodes, id: hexe_core::tree::NodeId, fallback: &str) -> String {
    nodes.tree().get(id).map_or_else(
        || fallback.to_owned(),
        |n| {
            n.value
                .as_ref()
                .map_or_else(|| n.label.text.clone(), |v| v.text.clone())
        },
    )
}

/// Teaching lines centred in `area`: a bold headline, then muted lines.
fn teach(
    lines: &[String],
    chain: &[crate::keymap::Context],
    area: Rect,
    frame: &mut Frame,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let text: Vec<Line> = lines
        .iter()
        .enumerate()
        .map(|(n, l)| {
            let filled = fill_marked(l, chain, &cx.labels, &cx.values);
            let style = if n == 0 {
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
            } else {
                theme.muted()
            };
            filled.line(style, theme)
        })
        .collect();
    let rows = u16::try_from(text.len()).unwrap_or(u16::MAX);
    let top = area.height.saturating_sub(rows) / 2;
    let body = Rect {
        x: area.x.saturating_add(1),
        width: area.width.saturating_sub(2),
        y: area.y.saturating_add(top),
        height: area.height.saturating_sub(top),
    };
    frame.render_widget(
        Paragraph::new(text)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        body,
    );
}

/// The empty-state lines of pane `pane`.
fn spec_lines(c: &Scry, pane: usize) -> Vec<String> {
    c.panes
        .specs()
        .get(pane)
        .map(|s| s.empty.iter().map(|l| (*l).to_owned()).collect())
        .unwrap_or_default()
}

/// Draws item list `list`.
#[allow(clippy::too_many_arguments)]
fn render_list(
    c: &Scry,
    nodes: &Nodes,
    index: TabId,
    list: usize,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = cx.show_focus && c.panes.focus() == list;
    let title = title_of(nodes, Ids::pane(list), "Item");
    let block = pane_block(&title, focused, theme);
    let inner = lens_padded(block.inner(rect), theme);
    frame.render_widget(block, rect);
    nodes.place_as(
        hits,
        rect,
        Ids::pane(list),
        HitTarget::Pane {
            tool: index,
            pane: list,
        },
    );
    hits.note(index, SLOT_ROWS + list, LayoutNote::Area(inner));
    if inner.height == 0 || inner.width < 4 {
        return;
    }
    if c.items.is_empty() {
        teach(&spec_lines(c, list), &c.pane_chain(list), inner, frame, cx);
        return;
    }
    let tree = nodes.tree();
    let Some(items) = tree.get(Ids::items(list)) else {
        return;
    };
    let top = items.count.map_or(0, |n| n.first_shown as usize);
    // The rows are the list's nodes (each an item, keyed by its number).
    let rows: Vec<(&crate::tree::Node, &super::Item)> = tree
        .children(items)
        .iter()
        .filter_map(|n| {
            let id = n.label.text.strip_prefix('#')?.parse::<u32>().ok()?;
            Some((n, c.items.iter().find(|i| i.id == id)?))
        })
        .collect();
    // The size column is as wide as the widest size shown.
    let size_w = rows
        .iter()
        .map(|(_, i)| width(&size_label(i.msg.len())))
        .max()
        .unwrap_or(0);
    for (k, (node, item)) in rows.iter().enumerate() {
        let Ok(k16) = u16::try_from(k) else { break };
        if k16 >= inner.height {
            break;
        }
        let r = Rect::new(inner.x, inner.y + k16, inner.width, 1);
        let is_picked = node.state.contains(NodeState::SELECTED);
        let mark = if is_picked { "▸ " } else { "  " };
        // The first line comes first (it tells items apart), then where
        // the item came from, muted, while there is room.
        let head = format!(
            "{mark}{:<4}{:>w$}  {}",
            format!("#{}", item.id),
            size_label(item.msg.len()),
            item.preview,
            w = usize::from(size_w),
        );
        let mut style = if is_picked {
            theme.selected()
        } else {
            theme.base()
        };
        if is_picked && focused {
            style = style.add_modifier(Modifier::BOLD);
        }
        let head = ellipsize(&head, inner.width);
        let room = inner.width.saturating_sub(width(&head));
        let tail = if room > 6 {
            ellipsize(&format!("  {}", item.label), room)
        } else {
            String::new()
        };
        let pad = " ".repeat(usize::from(room.saturating_sub(width(&tail))));
        let tail_style = theme.tint(style, theme.text_muted, is_picked);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(head, style),
                Span::styled(tail, tail_style),
                Span::styled(pad, style),
            ])),
            r,
        );
        nodes.place_as(
            hits,
            r,
            node.id,
            HitTarget::Row {
                tool: index,
                pane: list,
                row: u64::try_from(top + k).unwrap_or(u64::MAX),
            },
        );
    }
}

/// Draws diff side `side`.
#[allow(clippy::too_many_arguments)]
fn render_diff(
    c: &Scry,
    nodes: &Nodes,
    index: TabId,
    side: usize,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let pane = DIFF1 + side;
    let focused = cx.show_focus && c.panes.focus() == pane;
    let editor = c.shown.as_ref().and_then(|s| s.editor(side));
    let title = title_of(nodes, Ids::pane(pane), "Item diff");
    let title = ellipsize(&title, rect.width.saturating_sub(6));
    let block = pane_block(&title, focused, theme);
    let inner = lens_padded(block.inner(rect), theme);
    frame.render_widget(block, rect);
    nodes.place_as(
        hits,
        rect,
        Ids::pane(pane),
        HitTarget::Pane { tool: index, pane },
    );
    if inner.height == 0 || inner.width < 2 {
        return;
    }
    if let Some(ed) = editor {
        let view = ed.render(inner, frame.buffer_mut(), theme, focused);
        // The diff is the editor widget (a custom widget: its gestures
        // stay the pane's).
        hits.place(inner, Ids::viewer(pane), Part::Body);
        if focused {
            if let Some(p) = view.cursor {
                frame.set_cursor_position(p);
            }
        }
        hits.note(index, pane, LayoutNote::Editor(view));
        return;
    }
    let lines: Vec<String> = if let Some(p) = &c.pending {
        if side == 0 {
            vec![
                "Comparing…".to_owned(),
                format!("#{} and #{} · {}", p.ids[0], p.ids[1], p.job.mode.label()),
            ]
        } else {
            vec![
                "Comparing…".to_owned(),
                format!(
                    "{} and {}",
                    size_label(p.job.left.len()),
                    size_label(p.job.right.len())
                ),
            ]
        }
    } else if let Some(reason) = &c.failed {
        if side == 0 {
            vec!["Not compared".to_owned(), reason.clone()]
        } else {
            vec![
                "Not compared".to_owned(),
                "Compare bytes, or smaller items".to_owned(),
            ]
        }
    } else if side == 1 && c.items.len() >= 2 {
        vec![
            "No comparison yet".to_owned(),
            "{scry.words} words · {scry.bytes} bytes".to_owned(),
        ]
    } else {
        spec_lines(c, pane)
    };
    teach(&lines, &c.pane_chain(pane), inner, frame, cx);
}

/// Draws the comparison unified (Scry's one-pane layout) into `rect`.
#[allow(clippy::too_many_arguments)]
fn render_unified(
    c: &Scry,
    s: &Shown,
    nodes: &Nodes,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = cx.show_focus && c.panes.focus() >= DIFF1;
    let title = ellipsize(
        &title_of(nodes, Ids::pane(UNIFIED), "Unified diff"),
        rect.width.saturating_sub(6),
    );
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    nodes.place_as(
        hits,
        rect,
        Ids::pane(UNIFIED),
        HitTarget::Pane {
            tool: index,
            pane: DIFF1,
        },
    );
    hits.place(inner, Ids::viewer(UNIFIED), Part::Body);
    hits.note(index, SLOT_UNIFIED, LayoutNote::Area(inner));
    crate::scry::render::render_unified(&s.view, inner, frame.buffer_mut(), theme);
}

/// Draws Scry into `area`.
pub fn render(
    c: &Scry,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if area.height < 3 || area.width < 10 {
        return;
    }
    let geo = cx.theme.shell.geometry();
    let l = layout_in(area, c.lists_pct(), geo);
    // The frame's tree: the rows each list draws, the bar groups that fit.
    let rows = |list: usize| {
        l.lists.get(list).map_or(0, |r| {
            let inner = lens_padded(pane_block("", false, cx.theme).inner(*r), cx.theme);
            if inner.width < 4 {
                0
            } else {
                usize::from(inner.height)
            }
        })
    };
    let groups = bar_groups(c, Some(()));
    let f = super::tree::Frame {
        lists: [
            (c.top.first().copied().unwrap_or(0), rows(0)),
            (c.top.get(1).copied().unwrap_or(0), rows(1)),
        ],
        bar: Some(bar_fit(&groups, l.bar)),
    };
    let built = super::tree::build(c, &f, &groups, cx.show_focus);
    let root = hexe_core::tree::NodeSpec::new(
        crate::dispatch::root_key(),
        hexe_core::tree::Role::Window,
        hexe_core::tree::TreeText::hexe("HEXE"),
    )
    .child(built.spec);
    let nodes = Nodes::new(root, built.resolve);
    for list in 0..=LIST2 {
        if let Some(r) = l.lists.get(list) {
            render_list(c, &nodes, index, list, *r, frame, hits, cx);
        }
    }
    render_bar(&groups, &nodes, l.bar, frame, hits, cx);
    match c
        .shown
        .as_ref()
        .filter(|s| s.layout() == DiffLayout::Unified)
    {
        // Scry's unified layout: one pane over both diff halves.
        Some(s) => {
            let rect = l.diffs[0].union(l.diffs[1]);
            render_unified(c, s, &nodes, index, rect, frame, hits, cx);
        }
        None => {
            for side in 0..2 {
                if let Some(r) = l.diffs.get(side) {
                    render_diff(c, &nodes, index, side, *r, frame, hits, cx);
                }
            }
        }
    }
    crate::shell::draw_separators(frame.buffer_mut(), &l.lists, cx.theme);
    crate::shell::draw_separators(frame.buffer_mut(), &l.diffs, cx.theme);
    // Resizable split panes: the lists/diffs divider on the lists' bottom
    // border (no control sits there, so topmost is safe and grabbable).
    note_gutters(hits, index, area, &gutters(c, area, geo));
}
