//! The lens shell's Proxy history message panes (U4): an opened exchange's
//! request and response under the header correction (`docs/ux/shell.md`
//! L5, L18) with the view switches `brief  raw  hex` and `raw  hex  render`.

use ratatui::layout::Rect;
use ratatui::Frame;

use super::actions::InterceptCmd;
use super::render::{empty_state, truncation_caveat};
use super::{columns, Proxy, PANES, REQUEST, RESPONSE};
use crate::action::{Action, ViewCmd};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::render_view::{self, RenderCmd};
use crate::tools::peek::{self, MsgView};
use crate::tools::tab::TabId;
use crate::tools::{border, fill_marked, Filled, RenderCx, ToolView};

/// Draws message pane `pane` of an opened exchange.
pub(super) fn render_message(
    p: &Proxy,
    index: TabId,
    pane: usize,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let is_focused = cx.show_focus && p.panes.focus() == pane;
    // Q6: the tutorial's `region:request` / `region:response` anchors.
    hits.name(
        rect,
        if pane == REQUEST {
            crate::tutorial::anchor::Region::Request
        } else {
            crate::tutorial::anchor::Region::Response
        },
    );
    let record = p.shown_record();
    let editor = record.and_then(|l| {
        if pane == REQUEST {
            Some(&l.request)
        } else {
            l.response.as_ref()
        }
    });
    let render_on = pane == RESPONSE
        && p.render.enabled()
        && record.is_some_and(|l| l.record.response.is_some());
    let rendering = render_on && p.render.rendering();
    let brief = pane == REQUEST && p.traffic.req_view == MsgView::Brief;
    let shown = (!rendering)
        .then(|| editor.zip(record))
        .flatten()
        .map(|(ed, l)| {
            let full = if pane == REQUEST {
                Some(l.record.request.len())
            } else {
                l.record.response.as_ref().map(|m| m.len())
            };
            (ed.status(), full.and_then(truncation_caveat))
        });
    let caveat = !brief
        && shown
            .as_ref()
            .is_some_and(|(st, c)| border::has_caveat(st, c.as_slice()));
    let name = if pane == REQUEST {
        "Request"
    } else {
        "Response"
    };
    // L18: the status only while line 1 is off screen.
    let status = record
        .filter(|l| pane == RESPONSE && l.record.response.is_some())
        .filter(|_| rendering || editor.is_some_and(|e| !e.at_top()))
        .and_then(|l| peek::status_of(&l.record.summary, editor));
    let code = status.as_ref().map(|(c, _)| *c);
    let titles = match record {
        Some(l) if pane == REQUEST => {
            peek::rule_titles(name, None, Some(l.record.request.len() as u64), None)
        }
        Some(l) => match l.record.response.as_ref() {
            Some(m) => peek::rule_titles(
                name,
                status,
                Some(m.len() as u64),
                peek::response_took(&l.record.summary, true),
            ),
            None => vec![name.to_owned()],
        },
        None => vec![name.to_owned()],
    };
    // UA2 (EDITOR-03): each chip carries its own pane, so a click switches
    // the pane it sits on whichever is focused; the response gets `hex`.
    let pane_view = |response: bool, view: ViewCmd| {
        Action::Intercept(InterceptCmd::PaneView { response, view })
    };
    let mut switch: Vec<(&str, Action, bool)> = Vec::new();
    if pane == REQUEST && editor.is_some() {
        switch.extend(p.traffic.req_view.items().into_iter().map(
            |(label, action, on)| match action {
                Action::View(v) => (label, pane_view(false, v), on),
                other => (label, other, on),
            },
        ));
    } else if pane == RESPONSE && (editor.is_some() || render_on) {
        let hex = p.traffic.resp_view == MsgView::Hex;
        switch.push(("raw", pane_view(true, ViewCmd::Raw), !rendering && !hex));
        switch.push(("hex", pane_view(true, ViewCmd::Hex), !rendering && hex));
        if render_on {
            switch.push(("render", Action::Render(RenderCmd::ShowRender), rendering));
        }
    }
    // QA-1623, U5: the selected row's comment is on the exchange header
    // (`LensData::exchange_line`), not in the rule.
    let comment = None;
    let inner = peek::message_rule(
        &titles, &switch, is_focused, caveat, comment, rect, frame, hits, theme,
    );
    peek::paint_status(code, rect, frame.buffer_mut(), theme);
    let chain = p.pane_chain(pane);
    // L5: content starts one cell in; numbered lines (U5) put their gutter
    // in that cell budget instead (mock 5: `  1 POST …` from the edge).
    let numbered = !brief && editor.is_some_and(|e| e.options().line_numbers);
    let pad = u16::from(!numbered);
    let content = Rect {
        x: inner.x.saturating_add(pad),
        width: inner.width.saturating_sub(pad),
        ..inner
    };
    if rendering {
        render_view::draw::body(&p.render, content, &chain, frame, hits, cx);
        render_view::draw::selection_status(&p.render, rect, frame, theme);
        return;
    }
    if let (Some(ed), Some((status, caveat))) = (editor, shown) {
        if brief {
            let d = crate::tools::brief::draw(
                ed,
                &p.traffic.fold,
                p.traffic.req_scroll,
                content,
                frame.buffer_mut(),
                theme,
            );
            if let Some(r) = d.fold {
                hits.push(
                    r,
                    HitTarget::Button(Box::new(Action::Intercept(InterceptCmd::PaneView {
                        response: false,
                        view: ViewCmd::Raw,
                    }))),
                );
            }
            return;
        }
        let view = ed.render(content, frame.buffer_mut(), theme, is_focused);
        if is_focused {
            if let Some(pos) = view.cursor {
                frame.set_cursor_position(pos);
            }
        }
        hits.note(index, pane, LayoutNote::Editor(view));
        border::editor_status(
            &status,
            caveat,
            is_focused,
            rect,
            frame.buffer_mut(),
            hits,
            theme,
        );
        return;
    }
    let selected = p.table.selected_id();
    let lines: Vec<Filled> = match (selected, record) {
        (Some(_), Some(l)) => vec![
            Proxy::outcome_line(&l.record).into(),
            Proxy::recorded_line(&l.record).into(),
        ],
        (Some(id), None) if p.load_error.as_ref().is_some_and(|(e, _)| *e == id) => vec![
            format!("Cannot show {id}").into(),
            columns::clean(p.load_error.as_ref().map_or("", |(_, e)| e.as_str())).into(),
        ],
        (Some(id), None) => vec![format!("Loading {id}…").into()],
        (None, _) => PANES
            .get(pane)
            .map(|s| {
                s.empty
                    .iter()
                    .map(|l| fill_marked(l, &chain, &cx.labels, &cx.values))
                    .collect::<Vec<Filled>>()
            })
            .unwrap_or_default(),
    };
    empty_state(&lines, inner, frame, theme);
}
