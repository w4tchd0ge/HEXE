//! Drawing the intercept view (B3). Pure: reads the view, writes the frame
//! and the hit map (buttons, Pending rows, panes) plus layout feedback.
//!
//! Buttons that send or drop traffic fire on **release** inside the same
//! button ([`HitTarget::ReleaseButton`]), so dragging off cancels. Forward
//! and Drop carry the id of the item they were drawn for: if the queue
//! moves on between press and release, the button under the pointer is a
//! different target and nothing fires. Forward all carries the queue
//! generation and the intercept switch the state it sets, for the same
//! reason.

use hexe_core::intercept::{InterceptKind, InterceptSummary};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::actions::InterceptCmd;
use super::columns;
use super::intercept::{
    target_note, InterceptView, Loaded, MESSAGE, QUEUE, SLOT_EDITOR, SLOT_QUEUE, WILL_CLOSE,
};
use super::render::empty_state;
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::theme::Theme;
use crate::tools::tab::TabId;
use crate::tools::{border, fill_marked, pane_block, pane_block_marked, Filled, RenderCx};

/// Toolbar, message pane and Pending pane inside the view's `area`. The
/// Pending pane is as tall as its rows (at least one) up to a third of the
/// area.
pub fn rects(area: Rect, pending: usize) -> [Rect; 3] {
    let [toolbar, rest] =
        Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    let want = u16::try_from(pending.max(1))
        .unwrap_or(u16::MAX)
        .saturating_add(2);
    let cap = (rest.height / 3).max(3);
    let [message, queue] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(want.min(cap))]).areas(rest);
    [toolbar, message, queue]
}

/// Draws the whole view.
pub fn render(
    v: &InterceptView,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let [toolbar, message, queue] = rects(area, v.queue().len());
    hits.push(
        message,
        HitTarget::Pane {
            tool: index,
            pane: MESSAGE,
        },
    );
    hits.push(
        queue,
        HitTarget::Pane {
            tool: index,
            pane: QUEUE,
        },
    );
    render_toolbar(v, toolbar, frame, hits, cx.theme);
    render_message(v, index, message, frame, hits, cx);
    render_queue(v, index, queue, frame, hits, cx);
}

/// One toolbar button.
struct Button {
    label: String,
    style: Style,
    target: Option<HitTarget>,
}

fn button(label: &str, style: Style, action: Option<Action>, release: bool) -> Button {
    Button {
        label: format!("[ {label} ]"),
        style,
        target: action.map(|a| {
            if release {
                HitTarget::ReleaseButton(Box::new(a))
            } else {
                HitTarget::Button(Box::new(a))
            }
        }),
    }
}

fn render_toolbar(
    v: &InterceptView,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let bold = Modifier::BOLD;
    let off = Style::default().fg(theme.text_disabled);
    let current = v.current();
    let forward = match current {
        Some(id) => button(
            "Forward",
            Style::default().fg(theme.accent).add_modifier(bold),
            Some(Action::Intercept(InterceptCmd::ForwardItem(id))),
            true,
        ),
        None => button("Forward", off, None, true),
    };
    let drop = match current {
        Some(id) => button(
            "Drop",
            Style::default().fg(theme.danger).add_modifier(bold),
            Some(Action::Intercept(InterceptCmd::DropItem(id))),
            true,
        ),
        None => button("Drop", off, None, true),
    };
    // Forward all and the switch carry what they were drawn for (the queue
    // generation, the state they change), like Forward and Drop carry the
    // id: a release after the queue or state changed hits another target.
    let all_live = v.enabled() || !v.queue().is_empty();
    let forward_all = button(
        "Forward all",
        if all_live {
            Style::default().fg(theme.text)
        } else {
            off
        },
        all_live.then_some(Action::Intercept(InterceptCmd::ForwardAllAt(
            v.generation(),
        ))),
        true,
    );
    let toggle = if v.enabled() {
        button(
            "Intercept is on",
            Style::default().fg(theme.warn).add_modifier(bold),
            Some(Action::Intercept(InterceptCmd::SetEnabled(false))),
            true,
        )
    } else {
        button(
            "Intercept is off",
            theme.muted(),
            Some(Action::Intercept(InterceptCmd::SetEnabled(true))),
            true,
        )
    };
    let responses = button(
        if v.responses() {
            "Responses on"
        } else {
            "Responses off"
        },
        if v.responses() {
            Style::default().fg(theme.text)
        } else {
            theme.muted()
        },
        Some(Action::Intercept(InterceptCmd::ToggleResponses)),
        false,
    );

    // Left group, then the right-aligned switches. When short of room,
    // Responses goes first, then Forward all (both stay in the palette).
    let mut left = vec![forward, drop, forward_all];
    let mut right = vec![toggle, responses];
    let width = |bs: &[Button]| -> u16 {
        bs.iter()
            .map(|b| u16::try_from(columns::cells(&b.label)).unwrap_or(0) + 1)
            .sum()
    };
    let room = area.width.saturating_sub(1);
    if width(&left) + width(&right) > room {
        right.pop();
    }
    if width(&left) + width(&right) > room {
        left.pop();
    }
    let mut x = area.x + 1;
    for b in &left {
        x = draw_button(b, x, area, frame, hits);
    }
    let mut x = (area.x + area.width).saturating_sub(width(&right));
    for b in &right {
        x = draw_button(b, x, area, frame, hits);
    }
}

/// Draws `b` at column `x` of `row`; returns the next free column.
fn draw_button(b: &Button, x: u16, row: Rect, frame: &mut Frame, hits: &mut HitMap) -> u16 {
    let w = u16::try_from(columns::cells(&b.label)).unwrap_or(0);
    let end = row.x + row.width;
    if x >= end {
        return x;
    }
    let r = Rect::new(x, row.y, w.min(end - x), 1);
    frame.render_widget(Paragraph::new(Span::styled(b.label.clone(), b.style)), r);
    if let Some(t) = &b.target {
        hits.push(r, t.clone());
    }
    x.saturating_add(w).saturating_add(1)
}

/// `Intercept · request 2 of 3 · edited`.
fn message_title(v: &InterceptView) -> String {
    let (Some(s), Some(i)) = (v.current_summary(), v.current_index()) else {
        return "Intercept".to_owned();
    };
    let kind = match s.kind {
        InterceptKind::Request => "request",
        InterceptKind::Response => "response",
        InterceptKind::WsToServer => "WebSocket message to server",
        InterceptKind::WsToClient => "WebSocket message to client",
    };
    let mut t = format!("Intercept · {kind} {} of {}", i + 1, v.queue().len());
    match v.current_loaded() {
        Some(l) if l.too_large => t.push_str(" · too large to edit"),
        Some(l) if l.is_edited() => t.push_str(" · edited"),
        _ => {}
    }
    t
}

/// Least room the URL keeps on the info line before the rest is cut.
const MIN_URL: usize = 12;

/// The line above the editor: what, where it really goes (when that is
/// not the URL the client wrote), from whom, since when. Fitted to `max`
/// cells: the URL is cut first (down to [`MIN_URL`]) so the real target
/// stays readable, then the line's tail.
fn info_line(s: &InterceptSummary, theme: &Theme, max: u16) -> Line<'static> {
    let (arrow, head) = match s.kind {
        InterceptKind::Request => ("→ ", columns::clean(&s.method)),
        InterceptKind::WsToServer => ("→ ", format!("ws:{} message to", columns::clean(&s.method))),
        InterceptKind::WsToClient => (
            "← ",
            format!("ws:{} message from", columns::clean(&s.method)),
        ),
        InterceptKind::Response => (
            "← ",
            match s.status {
                Some(code) => format!("{code} for {}", columns::clean(&s.method)),
                None => format!("response for {}", columns::clean(&s.method)),
            },
        ),
    };
    let url = columns::clean(&s.url);
    let note = target_note(s).map(|t| format!(" · to {t}"));
    let tail = format!(
        " · from {} · {}",
        s.client_addr,
        columns::clock(s.queued_at)
    );
    let others = columns::cells(arrow)
        + columns::cells(&head)
        + 1
        + note.as_deref().map_or(0, columns::cells)
        + columns::cells(&tail);
    let url_room = usize::from(max).saturating_sub(others).max(MIN_URL);
    let url = columns::fit(&url, u16::try_from(url_room).unwrap_or(u16::MAX));
    let mut spans = vec![
        Span::styled(arrow, theme.accented()),
        Span::styled(
            head,
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" {url}"), Style::default().fg(theme.text)),
    ];
    if let Some(note) = note {
        spans.push(Span::styled(note, Style::default().fg(theme.warn)));
    }
    spans.push(Span::styled(tail, theme.muted()));
    fit_line(Line::from(spans), max)
}

/// Cuts a styled line to `max` cells (the last span gets the `…`).
fn fit_line(line: Line<'static>, max: u16) -> Line<'static> {
    let mut left = usize::from(max);
    let mut out = Vec::new();
    for span in line.spans {
        let w = columns::cells(&span.content);
        if w <= left {
            left -= w;
            out.push(span);
            continue;
        }
        let cut = columns::fit(&span.content, u16::try_from(left).unwrap_or(0));
        out.push(Span::styled(cut, span.style));
        break;
    }
    Line::from(out)
}

fn render_message(
    v: &InterceptView,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = cx.show_focus && v.panes().focus() == MESSAGE;
    let title = message_title(v);
    // Lens (QA-2103, shell.md L9): an unfocused pane's caveat is the `!` on
    // its rule; the focused editor's status goes to the status line.
    let caveat = v
        .current_loaded()
        .is_some_and(|l| l.warning.is_some() || l.editor.status().hint.is_some());
    let block = pane_block_marked(&title, focused, caveat, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let Some(summary) = v.current_summary() else {
        let chain = v.pane_chain(MESSAGE);
        let lines: Vec<Filled> = v
            .empty_lines()
            .iter()
            .map(|l| fill_marked(l, &chain, &cx.labels, &cx.values))
            .collect();
        empty_state(&lines, inner, frame, theme);
        return;
    };
    if inner.height == 0 || inner.width < 3 {
        return;
    }
    let info = Rect {
        x: inner.x + 1,
        width: inner.width - 2,
        height: 1,
        ..inner
    };
    frame.render_widget(Paragraph::new(info_line(summary, theme, info.width)), info);
    let body = Rect {
        y: inner.y + 1,
        height: inner.height - 1,
        ..inner
    };
    let Some(loaded) = v.current_loaded() else {
        empty_state(&["Loading the message…".to_owned()], body, frame, theme);
        return;
    };
    if body.height > 0 {
        let view = loaded
            .editor
            .render(body, frame.buffer_mut(), theme, focused);
        if focused {
            if let Some(pos) = view.cursor {
                frame.set_cursor_position(pos);
            }
        }
        hits.note(index, SLOT_EDITOR, LayoutNote::Editor(view));
    }

    let fix = cx
        .labels
        .compact_preferring(&Action::FixContentLength, &v.pane_chain(MESSAGE), None);
    if theme.shell.is_lens() {
        let caveats: Vec<String> = warning_text(loaded, fix.as_deref()).into_iter().collect();
        border::editor_status_fit(
            &loaded.editor.status(),
            &caveats,
            focused,
            rect,
            frame.buffer_mut(),
            hits,
            theme,
        );
    } else if rect.height >= 2 && rect.width >= 10 {
        let line = border_status(loaded, fix.as_deref(), rect.width - 6, theme);
        border::draw_line(&line, rect, frame.buffer_mut(), theme);
    }
}

/// The framing warning as a caveat (`! …`), naming `fix` (its live key)
/// when Fix Content-Length would cure it (C5).
fn warning_text(loaded: &Loaded, fix: Option<&str>) -> Option<String> {
    loaded.warning.as_ref().map(|w| match fix {
        Some(k) if loaded.fixable => {
            let what = w.strip_suffix(WILL_CLOSE).unwrap_or(w);
            format!("! {what} · {k} fixes{WILL_CLOSE}")
        }
        _ => format!("! {w}"),
    })
}

/// The bottom border: the shared editor status (position, caveat,
/// detection) with the framing warning, if any, as the caveat (`warn`,
/// bold, `! `). The shared narrowing order applies, so the caret position
/// is never dropped (editor spec section 6). When Fix Content-Length would
/// cure it, the warning names `fix` (its live key) before the consequence,
/// so the key survives the caveat's truncation longest (C5).
fn border_status(loaded: &Loaded, fix: Option<&str>, width: u16, theme: &Theme) -> Line<'static> {
    let mut status = loaded.editor.status();
    let warning = warning_text(loaded, fix);
    if warning.is_some() {
        status.hint = warning;
    }
    let mut line = status.line(width, theme);
    if loaded.warning.is_some() {
        for span in &mut line.spans {
            if span.content.starts_with("! ") {
                span.style = span.style.add_modifier(Modifier::BOLD);
            }
        }
    }
    line
}

fn render_queue(
    v: &InterceptView,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = cx.show_focus && v.panes().focus() == QUEUE;
    let n = v.queue().len();
    let title = if n == 0 {
        "Pending".to_owned()
    } else {
        format!("Pending · {n}")
    };
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    hits.note(index, SLOT_QUEUE, LayoutNote::Area(inner));
    if n == 0 {
        empty_state(&["Nothing pending".to_owned()], inner, frame, theme);
        return;
    }
    let digits = n.to_string().len();
    // `ws:binary` needs 9 cells; HTTP-only queues keep the 7-cell column.
    let what_w = if v.queue().iter().any(|s| s.kind.is_ws()) {
        9
    } else {
        7
    };
    let current = v.current();
    for k in 0..inner.height {
        let i = v.queue_top() + usize::from(k);
        let Some(s) = v.queue().get(i) else { break };
        let r = Rect {
            y: inner.y + k,
            height: 1,
            ..inner
        };
        hits.push(
            r,
            HitTarget::Row {
                tool: index,
                pane: QUEUE,
                row: i as u64,
            },
        );
        let selected = current == Some(s.id);
        // One cell of padding at each end (shell spec section 1); the
        // selected row's background spans the padding too.
        let text = super::render::padded(r, theme);
        if selected {
            frame.render_widget(Paragraph::new("").style(selected_style(theme)), r);
        }
        let line = queue_row(
            s,
            (i, digits, what_w),
            selected,
            v.is_edited(s.id),
            text.width,
            theme,
        );
        frame.render_widget(Paragraph::new(line), text);
    }
}

/// The selected Pending row.
fn selected_style(theme: &Theme) -> Style {
    theme.selected()
}

/// `at`: the row index, its number's width and the `what` column's width.
fn queue_row(
    s: &InterceptSummary,
    at: (usize, usize, usize),
    selected: bool,
    edited: bool,
    width: u16,
    theme: &Theme,
) -> Line<'static> {
    let base = if selected {
        selected_style(theme)
    } else {
        Style::default().fg(theme.text)
    };
    let (i, digits, what_w) = at;
    let tint = |c| theme.tint(base, c, selected);
    let (arrow, what) = match s.kind {
        InterceptKind::Request => ("→", columns::clean(&s.method)),
        InterceptKind::WsToServer => ("→", format!("ws:{}", columns::clean(&s.method))),
        InterceptKind::WsToClient => ("←", format!("ws:{}", columns::clean(&s.method))),
        InterceptKind::Response => (
            "←",
            s.status
                .map_or_else(|| "resp".to_owned(), |c| c.to_string()),
        ),
    };
    let time = columns::clock(s.queued_at);
    let head = format!("{:>digits$} {arrow} ", i + 1);
    let what = columns::pad(&what, u16::try_from(what_w).unwrap_or(7), false);
    // Marker, edited mark, space, head, what, space, url, space, time.
    let fixed = 3 + columns::cells(&head) + what_w + 1 + 1 + time.len();
    let url_w = usize::from(width).saturating_sub(fixed);
    let url = columns::pad(
        &columns::clean(&s.url),
        u16::try_from(url_w).unwrap_or(0),
        false,
    );
    Line::from(vec![
        Span::styled(
            if selected { "▸" } else { " " },
            tint(theme.accent).add_modifier(Modifier::BOLD),
        ),
        // Unsent edits: the same `•` Recast's tab strip uses.
        Span::styled(
            if edited { "•" } else { " " },
            tint(theme.warn).add_modifier(Modifier::BOLD),
        ),
        Span::styled(" ", base),
        Span::styled(
            head,
            tint(if selected {
                theme.selection_fg
            } else {
                theme.text_muted
            }),
        ),
        Span::styled(what, base.add_modifier(Modifier::BOLD)),
        Span::styled(" ", base),
        Span::styled(url, base),
        Span::styled(" ", base),
        Span::styled(
            time,
            tint(if selected {
                theme.selection_fg
            } else {
                theme.text_muted
            }),
        ),
    ])
}
