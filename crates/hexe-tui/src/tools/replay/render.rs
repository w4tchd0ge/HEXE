//! Drawing Replay as (`docs/ux/replay-as.md` §2) from its tree: the table,
//! its verbs, and the request and answer of the row under the cursor.

use hexe_core::tree::{NodeKey, NodeSpec, Role, TreeText};
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use super::tree::{build, Frame as Shape, Ids};
use super::{Replay, ANSWER, COLUMNS, REQUEST, TABLE, VERBS};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::tools::lens_tree::Nodes;
use crate::tools::proxy::{columns, render::padded};
use crate::tools::tab::TabId;
use crate::tools::{pane_block, RenderCx};
use crate::ui::roles::toolbar::{self, Hint, Hints, Weight};
use crate::ui::roles::{Paint, Part};

/// Cells before the first column: the cue and the mark.
const LEAD: u16 = 3;
/// From this width the request and the answer stand side by side.
const SIDE_BY_SIDE: u16 = 100;

/// Where the parts go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Layout {
    /// The rule and the table under it.
    pub table: Rect,
    /// The verbs' row.
    pub verbs: Rect,
    /// The request.
    pub request: Rect,
    /// The answer (empty while the request has its place).
    pub answer: Rect,
}

/// Lays `area` out for `rows` table rows; `answer`: the one lower pane of a
/// narrow screen shows the answer.
pub(super) fn layout(area: Rect, rows: usize, answer: bool) -> Layout {
    let rows = u16::try_from(rows).unwrap_or(u16::MAX);
    // The rule, the header and the rows, at most half of the height.
    let top = rows
        .saturating_add(2)
        .min((area.height / 2).max(4))
        .min(area.height);
    let table = Rect {
        height: top,
        ..area
    };
    let verbs = Rect {
        y: area.y + top,
        height: 1.min(area.height - top),
        ..area
    };
    let lower = Rect {
        y: verbs.y + verbs.height,
        height: area.height - top - verbs.height,
        ..area
    };
    let none = Rect::default();
    let (request, answer) = if area.width >= SIDE_BY_SIDE {
        let half = area.width / 2;
        (
            Rect {
                width: half,
                ..lower
            },
            Rect {
                x: lower.x + half + 1,
                width: lower.width.saturating_sub(half + 1),
                ..lower
            },
        )
    } else if answer {
        (none, lower)
    } else {
        (lower, none)
    };
    Layout {
        table,
        verbs,
        request,
        answer,
    }
}

/// Draws the view.
pub(super) fn render(
    t: &Replay,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let l = t.layout(area);
    let body_h = usize::from(l.table.height.saturating_sub(2));
    let bar = u16::from(t.row_count() > body_h);
    let fitted = t.table.fit(COLUMNS, LEAD, area.width.saturating_sub(bar));
    let shape = Shape {
        fitted: Some(fitted.clone()),
        height: body_h,
    };
    let built = build(t, &shape, cx.show_focus);
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(built.spec);
    let nodes = Nodes::new(root, built.resolve);
    let pane = |pane| HitTarget::Pane { tool: index, pane };
    if t.shown.is_none() {
        nodes.place_as(hits, area, Ids::at("empty"), pane(TABLE));
        teach(&t.status_lines(), area, frame, cx);
    } else {
        // The table under its rule.
        let title = nodes
            .get(Ids::at("request"))
            .and_then(|n| n.value.as_ref())
            .map(|v| format!("Replay as · {}", v.text))
            .unwrap_or_default();
        let focused = cx.show_focus && t.form.is_none() && t.panes.focus() == TABLE;
        frame.render_widget(pane_block(&title, focused, theme), l.table);
        nodes.place_as(hits, l.table, Ids::at("request"), pane(TABLE));
        let rect = Rect {
            y: l.table.y + 1,
            height: l.table.height.saturating_sub(1),
            ..l.table
        };
        let mut look = t.table.look(
            Ids::table(),
            COLUMNS,
            &fitted,
            LEAD,
            body_h,
            |n| t.row(n),
            theme,
        );
        look.owner = Some((index, TABLE));
        if let Some(body) = nodes.table(Ids::table(), &look, rect, frame, hits, theme) {
            hits.note(index, TABLE, LayoutNote::Area(body));
        }
        verbs(t, &nodes, l.verbs, frame, hits, cx);
        for (p, rect) in [(REQUEST, l.request), (ANSWER, l.answer)] {
            message(t, &nodes, index, p, rect, frame, hits, cx);
        }
        if !l.request.is_empty() && !l.answer.is_empty() {
            crate::shell::draw_separators(frame.buffer_mut(), &[l.request, l.answer], theme);
        }
    }
    hits.note(index, crate::tools::PANES_AREA_NOTE, LayoutNote::Area(area));
    if let (Some(form), Some(node)) = (&t.form, nodes.get(Ids::form())) {
        let mut paint = Paint::new();
        form.paint(&mut paint);
        crate::ui::roles::form::draw(
            nodes.tree(),
            node,
            &form.layout(area, t.reveal),
            &nodes.actions(),
            &paint,
            area,
            frame,
            hits,
            theme,
        );
    }
}

fn verbs(
    t: &Replay,
    nodes: &Nodes,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let Some(bar) = nodes.get(Ids::verbs()) else {
        return;
    };
    let mut hints = Hints::new();
    for (i, v) in t.verbs().into_iter().enumerate() {
        hints.insert(
            Ids::verbs().child(&NodeKey::slot(v.key)),
            Hint {
                weight: if i == 0 { Weight::Button } else { Weight::Flat },
                // The last one gives way first; Send and the one with the
                // keys never do.
                drop: (i > 0 && !(t.verb == i && t.panes.focus() == VERBS))
                    .then(|| 10 - u8::try_from(i).unwrap_or(9).min(9)),
                ..Hint::default()
            },
        );
    }
    let actions = nodes.actions();
    toolbar::draw(
        nodes.tree(),
        bar,
        &hints,
        actions,
        rect,
        frame,
        hits,
        cx.theme,
    );
}

/// The request or the answer of the row under the cursor.
#[allow(clippy::too_many_arguments)] // one draw call per pane
fn message(
    t: &Replay,
    nodes: &Nodes,
    index: TabId,
    pane: usize,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if rect.height < 2 {
        return;
    }
    let theme = cx.theme;
    let id = Ids::at(if pane == REQUEST { "sent" } else { "answer" });
    let focused = cx.show_focus && t.form.is_none() && t.panes.focus() == pane;
    let block = pane_block("", focused, theme);
    let mut inner = padded(block.inner(rect), theme);
    let node = nodes.get(id);
    let title = node.and_then(|n| n.value.as_ref());
    let title = title.map_or("", |v| v.text.as_str());
    frame.render_widget(pane_block(title, focused, theme), rect);
    nodes.place_as(hits, rect, id, HitTarget::Pane { tool: index, pane });
    let note = node.and_then(|n| n.description.as_ref());
    for line in note.into_iter().flat_map(|n| n.text.lines()) {
        // The message keeps a line of its own.
        if inner.height < 2 {
            break;
        }
        let text = columns::fit(line, inner.width);
        let row = Rect { height: 1, ..inner };
        frame.render_widget(Paragraph::new(Span::styled(text, theme.muted())), row);
        inner.y += 1;
        inner.height -= 1;
    }
    let Some(ed) = t.editor(pane).filter(|_| !inner.is_empty()) else {
        return;
    };
    let view = ed.render(inner, frame.buffer_mut(), theme, focused);
    hits.place(inner, id, Part::Body);
    if let (true, Some(at)) = (focused, view.cursor) {
        frame.set_cursor_position(at);
    }
    hits.note(index, pane, LayoutNote::Editor(view));
}

/// Centred lines, the first bold.
fn teach(lines: &[String], area: Rect, frame: &mut Frame, cx: &RenderCx) {
    let theme = cx.theme;
    let text: Vec<Line> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let style = if i == 0 {
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
            } else {
                theme.muted()
            };
            Line::styled(l.clone(), style)
        })
        .collect();
    let top = area.height.saturating_sub(4) / 2;
    let body = Rect {
        x: area.x + 1,
        y: area.y + top,
        width: area.width.saturating_sub(2),
        height: area.height - top,
    };
    frame.render_widget(
        Paragraph::new(text)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        body,
    );
}
