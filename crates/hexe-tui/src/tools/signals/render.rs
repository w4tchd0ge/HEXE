//! Drawing the Signals view (`docs/ux/signals.md` §3) from its semantic
//! tree ([`super::tree`]). Pure: builds the frame's tree, draws from its
//! nodes and places each control as its node.

use hexe_core::tree::{NodeKey, NodeSpec, NodeState, Role, TreeText};
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::Frame;

use super::shown::Subject;
use super::tree::{self, Ids, Look, NAMES};
use super::{page, text, Signals, BACK, PAGE, PLANTED, SOURCES};
use super::{SLOT_BACK, SLOT_LIST, SLOT_ONE, SLOT_PLANTED};
use crate::action::{Action, CanaryCmd, OastCmd};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::shell::context_line::{ContextLine, Count, FilterSlot, QuickChip};
use crate::shell::lens::Lens;
use crate::theme::Theme;
use crate::tools::lens_tree::Nodes;
use crate::tools::proxy::columns;
use crate::tools::tab::TabId;
use crate::tools::{pane_block, RenderCx, ToolView as _};
use crate::tree::Node;
use crate::ui::roles::message::{self, pair};

/// The context line: the makers, the Oracle server's state and, where the
/// left bar does not hold them, the filter and the count.
pub(super) fn context_line<'a>(t: &'a Signals, cx: &RenderCx) -> ContextLine<'a> {
    let mut line = ContextLine::lens(Lens::Signals, None);
    if !cx.side_page {
        let key = cx
            .labels
            .primary_compact(&Action::Search, &t.pane_chain(PAGE))
            .unwrap_or_default();
        let filter = &t.page.filter;
        line.filter = if t.is_empty() && !t.page.typing {
            None
        } else if t.page.typing && t.on_page() {
            Some(FilterSlot::Editing {
                prefix: "/ ".to_owned(),
                input: crate::shell::context_line::Field::Line(filter),
                placeholder: "filter",
                focused: cx.show_focus,
            })
        } else if filter.text().is_empty() {
            Some(FilterSlot::Idle { key })
        } else {
            Some(FilterSlot::Active {
                key,
                text: columns::clean(filter.text()),
            })
        };
        if !t.is_empty() {
            let all = u64::try_from(t.snap.hits.len() + t.snap.waiting.len()).unwrap_or(u64::MAX);
            line.count = Some(Count {
                shown: u64::try_from(t.rows.len()).unwrap_or(u64::MAX),
                total: t.filtering().then_some(all),
                noun: "tokens",
            });
        }
    }
    for kind in &t.filter.kinds {
        line.chips.push(QuickChip::filter(
            kind.to_string(),
            true,
            Action::Oast(OastCmd::FilterKind(*kind)),
        ));
    }
    if t.filter.only.is_some() {
        line.chips.push(QuickChip::filter(
            "one token",
            true,
            Action::Oast(OastCmd::FilterPayload),
        ));
    }
    if t.source > 0 {
        let word = match SOURCES.get(t.source) {
            Some(Some(s)) => s.to_string(),
            _ => "browser".to_owned(),
        };
        line.chips.push(QuickChip::filter(
            format!("from {word}"),
            true,
            Action::Canary(CanaryCmd::HitsSource),
        ));
    }
    if !t.forms_hidden.is_empty() {
        let n = t.forms_hidden.len();
        line.chips.push(QuickChip::filter(
            format!("{n} form{} hidden", if n == 1 { "" } else { "s" }),
            true,
            Action::Canary(CanaryCmd::FormAll),
        ));
    }
    if t.oracle.kept_off() && !t.is_empty() {
        line.chips.push(QuickChip::command(
            "Turn on Oracle…",
            Action::Oast(OastCmd::AskAgain),
        ));
    }
    line.chips.push(QuickChip::command(
        "+ payload",
        Action::Oast(OastCmd::CopyPayload),
    ));
    line.chips.push(QuickChip::command(
        "+ canary",
        Action::Canary(CanaryCmd::New),
    ));
    crate::tools::oracle::status_crumb(&t.oracle, cx, &mut line);
    line
}

/// Draws the view.
pub(super) fn render(
    t: &Signals,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let rail = cx.side_page;
    let empty = t.is_empty();
    // The list above the panes, then the messages and their verbs.
    let list_rows = match (rail, empty) {
        (true, _) | (_, true) => 0,
        _ => page::rows_above(t, area.height).min(area.height),
    };
    let list = Rect {
        height: list_rows,
        ..area
    };
    let rest = Rect {
        y: area.y + list_rows,
        height: area.height - list_rows,
        ..area
    };
    let one = pair::one_fits(!t.panes.stacked_at(rest), rest.height);
    let verbs_row = u16::from(!one && !empty);
    let body = Rect {
        height: rest.height.saturating_sub(verbs_row),
        ..rest
    };
    let built = tree::build(t, Look { rail, one }, cx.show_focus);
    let root = NodeSpec::new(
        crate::dispatch::root_key(),
        Role::Window,
        TreeText::hexe("HEXE"),
    )
    .child(built.spec);
    let nodes = Nodes::new(root, built.resolve);
    if one && !empty {
        hits.note(index, SLOT_ONE, LayoutNote::Area(rest));
    }
    if !rail {
        hits.note(index, SLOT_LIST, LayoutNote::Area(list));
        page::draw_list(
            t,
            nodes.tree(),
            Ids::lens(),
            false,
            list,
            frame.buffer_mut(),
            hits,
            cx,
        );
    }
    if empty {
        let target = HitTarget::Pane {
            tool: index,
            pane: PAGE,
        };
        nodes.place_as(hits, area, Ids::empty(), target);
        draw_empty(t, &nodes, area, frame, hits, cx);
    } else if one {
        let shown = t.panes.shown_in(&[PLANTED, BACK]);
        draw_message(t, &nodes, index, shown, true, body, frame, hits, cx);
    } else {
        let fitted = t.panes.fit(body, cx.theme.shell.geometry());
        crate::tools::note_gutters(hits, index, body, &fitted.gutter_rects());
        for (pane, rect) in fitted.rects.iter().enumerate() {
            draw_message(t, &nodes, index, pane, false, *rect, frame, hits, cx);
        }
        fitted.draw_separators(frame.buffer_mut(), cx.theme);
        let row = Rect {
            y: body.bottom(),
            height: verbs_row.min(area.bottom().saturating_sub(body.bottom())),
            ..area
        };
        draw_verbs(&nodes, row, frame, hits, cx.theme);
    }
    draw_dialog(t, &nodes, area, frame, hits, cx);
    draw_response(t, &nodes, index, area, frame, hits, cx);
}

/// The "Edit Oracle's Response" form (K10), centred over the view.
fn draw_response(
    t: &Signals,
    nodes: &Nodes,
    index: TabId,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let Some(node) = nodes.tree().get(super::response::dialog_id()) else {
        return;
    };
    let Some(form) = super::response::layout_if(t, index, area) else {
        return;
    };
    let mut paint = crate::ui::roles::Paint::new();
    super::response::fill_if(t, &mut paint);
    crate::ui::roles::form::draw(
        nodes.tree(),
        node,
        &form,
        &nodes.actions(),
        &paint,
        area,
        frame,
        hits,
        cx.theme,
    );
}

/// `lines` centred in `area`, the first one bold.
fn centred(lines: &[String], area: Rect, frame: &mut Frame, theme: &Theme) {
    if area.is_empty() {
        return;
    }
    let text: Vec<Line> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let st = if i == 0 {
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
            } else {
                theme.muted()
            };
            Line::styled(l.clone(), st)
        })
        .collect();
    let rows = u16::try_from(text.len()).unwrap_or(u16::MAX);
    let top = area.height.saturating_sub(rows) / 2;
    let body = Rect {
        y: area.y + top,
        height: area.height - top,
        ..area
    };
    frame.render_widget(
        Paragraph::new(text)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true }),
        body,
    );
}

fn draw_empty(
    t: &Signals,
    nodes: &Nodes,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if !t.loaded {
        let line = match &t.error {
            Some(e) => format!("Could not be read · {}", columns::clean(e)),
            None => "Reading…".to_owned(),
        };
        return centred(&[line], area, frame, cx.theme);
    }
    let chain = t.pane_chain(PAGE);
    let [head, payload, canary] = text::EMPTY;
    let fill = |l: &str| crate::tools::fill_toast(l, &chain, &cx.labels, &cx.values);
    if let (Some(off), Some(again)) = (nodes.get(Ids::off()), nodes.get(Ids::ask_again())) {
        let teach = fill(canary);
        return draw_kept_off(nodes, (off, again), &teach, area, frame, hits, cx.theme);
    }
    let payload = text::oracle_down(t).unwrap_or_else(|| fill(payload));
    let lines = [fill(head), payload, fill(canary)];
    centred(&lines, area, frame, cx.theme);
}

/// The empty view after a no to one of Oracle's questions: which one it
/// was, and the button that asks it again.
fn draw_kept_off(
    nodes: &Nodes,
    (off, again): (&Node, &Node),
    teach: &str,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if area.is_empty() {
        return;
    }
    let bold = |s: Style| s.add_modifier(Modifier::BOLD);
    let muted = theme.muted();
    let width = area.width.min(64);
    let wrapped = |s: &str| {
        crate::ui::word_wrap(s, width)
            .into_iter()
            .map(move |l| Line::styled(l, muted))
            .collect::<Vec<_>>()
    };
    let mut lines = vec![
        Line::styled(
            off.label.text.clone(),
            bold(Style::default().fg(theme.text)),
        ),
        Line::raw(""),
    ];
    let why = off.value.as_ref().map_or("", |v| v.text.as_str());
    lines.extend(wrapped(why));
    lines.extend(wrapped(text::KEPT_OFF_MEANS));
    lines.push(Line::raw(""));
    // The button's row is kept whatever else is cut.
    lines.truncate(usize::from(area.height) - 1);
    let above = u16::try_from(lines.len()).unwrap_or(0);
    let mut below = vec![Line::raw("")];
    below.extend(wrapped(teach));
    below.truncate(usize::from(area.height - above - 1));
    let under = u16::try_from(below.len()).unwrap_or(0);
    let x = area.x + (area.width - width) / 2;
    let y = area.y + (area.height - above - 1 - under) / 2;
    frame.render_widget(Paragraph::new(lines), Rect::new(x, y, width, above));
    let button = format!("[ {} ]", again.label.text);
    let row = Rect::new(x, y + above, width, 1);
    let press = Rect {
        width: crate::ui::width(&button).min(width),
        ..row
    };
    let line = Line::from(vec![
        Span::styled(button, theme.accented()),
        Span::styled(" or Enter asks again", muted),
    ]);
    frame.render_widget(Paragraph::new(line), row);
    nodes.place(hits, press, again.id);
    frame.render_widget(
        Paragraph::new(below),
        Rect::new(x, y + above + 1, width, under),
    );
}

/// One message with its rule: the title, the switches, the bytes and the
/// bottom bar.
#[allow(clippy::too_many_arguments)] // tree, frame, hit map
fn draw_message(
    t: &Signals,
    nodes: &Nodes,
    index: TabId,
    pane: usize,
    one: bool,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if rect.is_empty() {
        return;
    }
    let theme = cx.theme;
    let focused = cx.show_focus && !t.on_page() && t.field.is_none() && t.panes.focus() == pane;
    let title = nodes
        .get(Ids::pane(pane))
        .and_then(|n| n.value.as_ref())
        .map_or(String::new(), |v| v.text.clone());
    let title = if one {
        pair::title_named(NAMES, &title)
    } else {
        title
    };
    let block = pane_block(&title, focused, theme);
    let mut inner = block.inner(rect);
    frame.render_widget(block, rect);
    let target = HitTarget::Pane { tool: index, pane };
    nodes.place_as(hits, rect, Ids::pane(pane), target);
    if one {
        let actions = nodes.actions();
        pair::draw(
            nodes.tree(),
            Ids::pair(),
            &actions,
            focused,
            rect,
            frame,
            hits,
            theme,
        );
    }
    let shown = t.shown(pane);
    let rendering = pane == BACK && t.rendering();
    let node = nodes.get(Ids::message(pane));
    let mark = hits.mark();
    if let (Some(node), Some(_), false) = (node, shown.pane(), rendering) {
        message::draw_switch(
            nodes.tree(),
            node,
            &nodes.actions(),
            rect,
            frame,
            hits,
            theme,
        );
    }
    // What does not fit in the rule takes the first row under it.
    let mut under = Rect {
        height: inner.height.min(1),
        ..inner
    };
    let mut used = false;
    if pane == BACK && t.back.response && t.render.has_subject() {
        let w = crate::render_view::draw::CHIPS_WIDTH;
        let at = crate::tools::border::rule_slot(rect, frame.buffer_mut(), w);
        let (x, y, max) = match at {
            Some(r) => (r.x, r.y, r.right()),
            None => (under.x, under.y, under.right()),
        };
        let w = crate::render_view::draw::chips(&t.render, x, y, max, frame, hits, theme);
        if at.is_none() && w > 0 {
            used = true;
            under.x = under.x.saturating_add(w + 2).min(under.right());
            under.width = inner.right().saturating_sub(under.x);
        }
    }
    if let Some(steps) = nodes.get(Ids::steps(pane)) {
        let w = steps_width(nodes, steps);
        let at = crate::tools::border::rule_slot(rect, frame.buffer_mut(), w);
        used |= at.is_none();
        draw_steps(nodes, steps, at.unwrap_or(under), frame, hits, theme);
    }
    if used {
        inner.y = inner.y.saturating_add(1).min(inner.bottom());
        inner.height = inner.height.saturating_sub(1);
    }
    if rendering {
        let chain = t.pane_chain(BACK);
        crate::render_view::draw::body(&t.render, inner, &chain, frame, hits, cx, (index, BACK));
        crate::render_view::draw::selection_status(&t.render, hits);
        return;
    }
    if let (Some(p), Some(node)) = (shown.pane(), node) {
        if let Some(view) = message::draw_pane(nodes.tree(), node, p, inner, frame, hits, theme) {
            let slot = if pane == PLANTED {
                SLOT_PLANTED
            } else {
                SLOT_BACK
            };
            hits.note(index, slot, LayoutNote::Editor(view));
        }
        message::draw_status(node, p, rect, frame, hits, theme);
        hits.wrap_presses(mark, |a| tree::in_pane(pane, a));
        return;
    }
    if pane == BACK && matches!(t.back.subject, Subject::Sighting(_)) {
        draw_sighting(t, index, inner, frame, hits, cx);
        return;
    }
    let mut lines = text::missing(t, pane);
    if pane == PLANTED {
        lines.extend(text::candidates(t, true));
    }
    centred(&lines, inner, frame, theme);
}

/// Cells the switch between requests or returns takes.
fn steps_width(nodes: &Nodes, steps: &Node) -> u16 {
    let kids = nodes.tree().children(steps);
    match &steps.value {
        // `‹ 3 of 16 ›`
        Some(v) => crate::ui::width(&v.text).saturating_add(4),
        None => {
            let labels: Vec<&str> = kids.iter().map(|k| k.label.text.as_str()).collect();
            crate::tools::peek::switch_width(&labels)
        }
    }
}

/// Draws the switch at the left of `rect`, what fits.
fn draw_steps(
    nodes: &Nodes,
    steps: &Node,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let kids = nodes.tree().children(steps);
    let mut x = rect.x;
    let mut cell = |text: String, style: Style, frame: &mut Frame| {
        let w = crate::ui::width(&text);
        let r = Rect::new(x, rect.y, w, 1);
        if rect.height == 0 || r.right() > rect.right() {
            return None;
        }
        frame.render_widget(Paragraph::new(Span::styled(text, style)), r);
        x = r.right();
        Some(r)
    };
    match (&steps.value, kids) {
        (Some(v), [prev, next]) => {
            if let Some(r) = cell("‹ ".to_owned(), theme.accented(), frame) {
                nodes.place(hits, r, prev.id);
            }
            let text = Style::default().fg(theme.text);
            let _ = cell(v.text.clone(), text, frame);
            if let Some(r) = cell(" ›".to_owned(), theme.accented(), frame) {
                nodes.place(hits, r, next.id);
            }
        }
        _ => {
            for tab in kids {
                let style = if tab.state.contains(NodeState::SELECTED) {
                    theme.active_subtab()
                } else {
                    theme.muted()
                };
                if let Some(r) = cell(format!(" {} ", tab.label.text), style, frame) {
                    nodes.place(hits, r, tab.id);
                }
            }
        }
    }
}

/// The verbs, flush right.
fn draw_verbs(nodes: &Nodes, row: Rect, frame: &mut Frame, hits: &mut HitMap, theme: &Theme) {
    let Some(group) = nodes.get(Ids::verbs()) else {
        return;
    };
    let mut right = row.right().saturating_sub(1);
    for b in nodes.tree().children(group).iter().rev() {
        let w = crate::ui::width(&b.label.text);
        let x = right.saturating_sub(w);
        if row.is_empty() || x <= row.x {
            break;
        }
        let r = Rect::new(x, row.y, w, 1);
        let st = Style::default().fg(theme.text);
        frame.render_widget(Paragraph::new(Span::styled(b.label.text.clone(), st)), r);
        nodes.place(hits, r, b.id);
        right = x.saturating_sub(4);
    }
}

fn draw_sighting(
    t: &Signals,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let chain = t.pane_chain(BACK);
    let lines: Vec<Line> = t
        .sighting_text()
        .into_iter()
        .map(|(label, text)| {
            // A page wrote the rest: only HEXE's own line has placeholders.
            let text = if label == "Oracle" {
                crate::tools::fill_toast(&text, &chain, &cx.labels, &cx.values)
            } else {
                text
            };
            Line::from(vec![
                Span::styled(columns::pad(label, 9, false), cx.theme.muted()),
                Span::raw(text),
            ])
        })
        .collect();
    let total = u64::try_from(lines.len()).unwrap_or(u64::MAX);
    let top = t.page.sighting_top.min(
        u16::try_from(lines.len())
            .unwrap_or(u16::MAX)
            .saturating_sub(rect.height),
    );
    frame.render_widget(Paragraph::new(lines).scroll((top, 0)), rect);
    crate::ui::kit::scrollbar::pane(
        rect,
        (index, BACK),
        total,
        u64::from(top),
        frame.buffer_mut(),
        hits,
        cx.theme,
    );
}

impl Signals {
    /// The sighting shown, a label and a text a line: what the page
    /// reported, cleaned, then HEXE's own `Oracle` line.
    pub(super) fn sighting_text(&self) -> Vec<(&'static str, String)> {
        use columns::clean;
        let Some(s) = &self.sighting else {
            return vec![("", "That sighting is no longer in the project".to_owned())];
        };
        let page = match s.page {
            Some(id) => format!("page #{id}"),
            None => "page not recorded".to_owned(),
        };
        let times = if s.count == 1 {
            "once".to_owned()
        } else {
            format!("{} times", s.count)
        };
        let seen = hexe_core::canary::pairing::ms_text(s.last_ms);
        let mut out = vec![
            ("", "DOM sighting · page-reported".to_owned()),
            ("Where", s.sink.as_str().to_owned()),
            ("Page", format!("{} · {page}", clean(&s.url))),
            ("Frame", clean(&s.frame_url)),
            ("Seen", format!("{seen} · {times}")),
        ];
        for (name, text) in [("Snippet", &s.snippet), ("Stack", &s.stack)] {
            for (n, l) in text.lines().enumerate() {
                out.push((if n == 0 { name } else { "" }, clean(l)));
            }
        }
        let oracle = match self.pair_report() {
            Some(Ok(r)) => r.line(),
            Some(Err(e)) => format!("unreadable · {}", clean(e)),
            None => "reading…".to_owned(),
        };
        out.push(("Oracle", oracle));
        out
    }
}

/// The one-line dialog, centred over the view.
fn draw_dialog(
    t: &Signals,
    nodes: &Nodes,
    area: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    use ratatui::widgets::{Block, BorderType, Borders, Clear};
    let tree = nodes.tree();
    let (Some(dialog), Some(field)) = (tree.get(Ids::dialog()), &t.field) else {
        return;
    };
    let kids = tree.children(dialog);
    let Some(input) = kids.iter().find(|n| n.role == Role::TextInput) else {
        return;
    };
    let theme = cx.theme;
    let w = area.width.min(56);
    let h = area.height.min(6);
    if w < 20 || h < 5 {
        return;
    }
    let rect = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    );
    frame.render_widget(Clear, rect);
    let base = theme.base().bg(theme.surface);
    let strong = theme
        .accented()
        .bg(theme.surface)
        .add_modifier(Modifier::BOLD);
    let muted = theme.muted().bg(theme.surface);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Thick)
        .border_style(Style::default().fg(theme.border_focus).bg(theme.surface))
        .title(Span::styled(format!(" {} ", dialog.label.text), strong))
        .style(base);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    // The dialog swallows a click (only outside cancels).
    nodes.place_as(hits, rect, dialog.id, HitTarget::Overlay);
    let prompt = Span::styled(format!(" {}: ", input.label.text), muted);
    frame.render_widget(Paragraph::new(prompt), Rect { height: 1, ..inner });
    let row = Rect::new(inner.x, inner.y + 1, inner.width.saturating_sub(1), 1);
    hits.text_field(row);
    crate::line_input::render_row(
        &field.text,
        Span::styled(" ", base),
        "",
        row,
        base.add_modifier(Modifier::UNDERLINED),
        true,
        theme,
        frame,
    );
    let y = inner.bottom().saturating_sub(1);
    let mut x = inner.x + 1;
    for b in kids.iter().filter(|n| n.role == Role::Button) {
        let label = format!("[ {} ]", b.label.text);
        let w = crate::ui::width(&label);
        if x.saturating_add(w) > inner.right() {
            break;
        }
        let r = Rect::new(x, y, w, 1);
        let confirm = b.key == NodeKey::slot("confirm");
        let style = if confirm { strong } else { base };
        frame.render_widget(Paragraph::new(Span::styled(label, style)), r);
        nodes.place(hits, r, b.id);
        x = x.saturating_add(w).saturating_add(2);
    }
    let keys = format!("Enter {} · Esc cancel", field.verb().to_lowercase());
    let w = crate::ui::width(&keys);
    if x.saturating_add(w) < inner.right() {
        let r = Rect::new(inner.right().saturating_sub(w + 1), y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(keys, muted)), r);
    }
}
