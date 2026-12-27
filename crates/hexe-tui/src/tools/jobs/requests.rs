//! The requests of the selected scan (`docs/ux/jobs.md` §12.5): a scan has
//! no output, so the pane beside the sections lists what it sent, read
//! from the history by the scan's session. Enter or a double click opens
//! one in Traffic. Nothing here sends anything.
//!
//! Methods, paths and hosts are untrusted text (escaped, one row each).

use hexe_core::graph::PivotAction;
use hexe_core::history::{HistoryId, HistorySummary};
use hexe_core::scanner::{ScanId, TaskState};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::hosts::Item;
use super::render::escaped;
use super::tree::Ids;
use super::{Jobs, JobsPort, OUTPUT, SLOT_TEXT};
use crate::action::Action;
use crate::engine::RequestId;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::theme::Theme;
use crate::tools::lens_tree::Nodes;
use crate::tools::proxy::columns;
use crate::tools::tab::TabId;
use crate::tools::{AppRequest, ToolCx};
use crate::ui::escape::escaped_text;

/// Most requests listed (a scan's budget is far smaller; Traffic has all).
pub(super) const MAX_ROWS: u32 = 500;

/// The requests of the selected scan, as read.
#[derive(Debug, Default)]
pub(super) struct Requests {
    /// The scan they are of, and how many it had sent when they were read.
    of: Option<(ScanId, usize)>,
    wait: Option<(RequestId, ScanId, usize)>,
    /// The requests, oldest first.
    pub rows: Vec<HistorySummary>,
    /// Why they could not be read.
    pub error: Option<String>,
    /// The one under the cursor.
    pub cursor: usize,
    /// The first one drawn.
    pub top: usize,
}

impl Jobs {
    /// Reads the selected scan's requests when they are not the ones held:
    /// another scan, or it sent more since. One read at a time.
    pub(super) fn refresh_requests(&mut self, port: Option<&dyn JobsPort>) {
        let Some((id, sent)) = self
            .picked_scan()
            .map(|l| (l.task.id.clone(), l.task.requests_sent))
        else {
            self.requests = Requests::default();
            return;
        };
        if self.requests.of.as_ref().is_some_and(|(i, _)| *i != id) {
            self.requests = Requests::default();
        }
        let have = |h: &Option<(ScanId, usize)>| h.as_ref() == Some(&(id.clone(), sent));
        if have(&self.requests.of) || self.requests.wait.as_ref().is_some_and(|w| w.1 == id) {
            return;
        }
        if let Some(r) = port.and_then(|p| p.scan_requests(id.session())) {
            self.requests.wait = Some((r, id, sent));
        }
    }

    /// Takes the answer to [`Self::refresh_requests`].
    pub(super) fn requests_reply(
        &mut self,
        request: RequestId,
        result: &Result<Vec<HistorySummary>, String>,
        port: Option<&dyn JobsPort>,
    ) {
        let Some((_, id, sent)) = self.requests.wait.take_if(|w| w.0 == request) else {
            return;
        };
        if self.picked_scan().is_some_and(|l| l.task.id == id) {
            match result {
                Ok(rows) => {
                    self.requests.rows.clone_from(rows);
                    self.requests.error = None;
                }
                Err(e) => self.requests.error = Some(e.clone()),
            }
            self.requests.of = Some((id, sent));
        }
        // It may have sent more while this was read.
        self.refresh_requests(port);
    }

    fn move_request(&mut self, to: usize) {
        let last = self.requests.rows.len().saturating_sub(1);
        let to = to.min(last);
        let rows = usize::from(self.text_rows.max(1));
        self.requests.cursor = to;
        if to < self.requests.top {
            self.requests.top = to;
        } else if to >= self.requests.top + rows {
            self.requests.top = to + 1 - rows;
        }
    }

    /// Scrolls the requests by `delta` rows.
    pub(super) fn scroll_requests(&mut self, delta: i32) {
        let rows = usize::from(self.text_rows.max(1));
        let max = self.requests.rows.len().saturating_sub(rows);
        let d = isize::try_from(delta).unwrap_or(0);
        self.requests.top = self.requests.top.saturating_add_signed(d).min(max);
    }

    /// Shows the requests from `top` on (a drag of their bar).
    pub(super) fn requests_to(&mut self, top: usize) {
        let rows = usize::from(self.text_rows.max(1));
        self.requests.top = top.min(self.requests.rows.len().saturating_sub(rows));
    }

    /// Opens the request under the cursor in Traffic.
    fn open_request(&self, cx: &mut ToolCx) {
        if let Some(r) = self.requests.rows.get(self.requests.cursor) {
            cx.request(AppRequest::Run(Box::new(in_traffic(r.id))));
        }
    }

    /// A press on request `row`.
    pub(super) fn request_click(&mut self, row: u64, open: bool, cx: &mut ToolCx) {
        self.move_request(usize::try_from(row).unwrap_or(usize::MAX));
        if open {
            self.open_request(cx);
        }
    }

    /// The keys of the requests; false: not one of them.
    pub(super) fn requests_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        let page = usize::from(self.text_rows.max(2)) - 1;
        let at = self.requests.cursor;
        let to = match action {
            Action::ScrollUp => at.saturating_sub(1),
            Action::ScrollDown => at + 1,
            Action::PageUp => at.saturating_sub(page),
            Action::PageDown => at + page,
            Action::ScrollTop => 0,
            Action::ScrollBottom => usize::MAX,
            Action::Key(k) if k.mods == Mods::NONE && k.key == Key::Up => at.saturating_sub(1),
            Action::Key(k) if k.mods == Mods::NONE && k.key == Key::Down => at + 1,
            Action::Confirm => {
                self.open_request(cx);
                return true;
            }
            _ => return false,
        };
        self.move_request(to);
        true
    }
}

/// `traffic.show…` of one request.
pub(super) fn in_traffic(id: HistoryId) -> Action {
    Action::Pivot(Box::new(PivotAction::ShowInTraffic(id)))
}

/// `GET /search?q=1`: a request's line, untrusted.
pub(super) fn request_text(r: &HistorySummary) -> String {
    let path = r
        .url
        .split_once("://")
        .and_then(|(_, rest)| rest.find('/').and_then(|i| rest.get(i..)))
        .unwrap_or(&r.url);
    format!("{} {path}", r.method)
}

/// Draws the selected scan's requests in the pane's body.
#[allow(clippy::too_many_arguments)] // tree, area, frame, hit map
pub(super) fn draw(
    j: &Jobs,
    index: TabId,
    body: Rect,
    focused: bool,
    frame: &mut Frame,
    hits: &mut HitMap,
    nodes: &Nodes,
    theme: &Theme,
) {
    let Some(l) = j.picked_scan() else {
        return;
    };
    if body.height < 3 || body.width < 10 {
        return;
    }
    let t = &l.task;
    let part = j
        .title_of(Item::Scan(t.number))
        .map_or_else(String::new, |t| t.part);
    let about = format!(
        "#{} {} · {part} · {}/{} requests",
        t.number,
        t.state.label(),
        t.requests_sent,
        t.budget
    );
    let row = |k: u16| Rect {
        y: body.y + k,
        height: 1,
        ..body
    };
    frame.render_widget(
        Paragraph::new(Line::from(escaped(
            &about,
            theme.muted(),
            theme,
            body.width,
        ))),
        row(0),
    );
    let area = Rect {
        y: body.y + 1,
        height: body.height - 1,
        ..body
    };
    hits.note(index, SLOT_TEXT, LayoutNote::Area(area));
    let q = &j.requests;
    if q.rows.is_empty() {
        let text = match (&q.error, q.of.is_some()) {
            (Some(e), _) => format!("Not read · {}", escaped_text(e)),
            (None, _) if t.requests_sent == 0 && t.state != TaskState::Running => {
                "It sent nothing".to_owned()
            }
            (None, true) => "No request yet".to_owned(),
            (None, false) => "Loading requests…".to_owned(),
        };
        frame.render_widget(
            Paragraph::new(Span::styled(columns::fit(&text, area.width), theme.muted())),
            row(1),
        );
        return;
    }
    let fit = usize::from(area.height);
    let bar = u16::from(q.rows.len() > fit);
    let top = q.top.min(q.rows.len().saturating_sub(fit));
    for (k, (i, r)) in q.rows.iter().enumerate().skip(top).take(fit).enumerate() {
        let Ok(k) = u16::try_from(k) else { break };
        let at = Rect {
            y: area.y + k,
            width: area.width - bar,
            height: 1,
            ..area
        };
        let size = r.response_len.map_or_else(String::new, columns::size);
        let tail = format!(" {:>4} {size:>8}", columns::status_text(r));
        let head = format!("#{} ", r.id.0);
        let room = at.width.saturating_sub(crate::ui::width(&tail));
        let mut spans = vec![Span::styled(head.clone(), theme.muted())];
        spans.extend(escaped(
            &request_text(r),
            theme.base(),
            theme,
            room.saturating_sub(crate::ui::width(&head)),
        ));
        let used: u16 = spans.iter().map(|s| crate::ui::width(&s.content)).sum();
        spans.push(Span::raw(
            " ".repeat(usize::from(room.saturating_sub(used))),
        ));
        spans.push(Span::styled(tail, theme.http_status(r.status)));
        frame.render_widget(Paragraph::new(Line::from(spans)), at);
        if q.cursor == i {
            let style: Style = if focused {
                theme.selected()
            } else {
                theme.selected().remove_modifier(Modifier::BOLD)
            };
            frame.buffer_mut().set_style(at, style);
        }
        nodes.place_as(
            hits,
            at,
            Ids::request(r.id),
            HitTarget::Row {
                tool: index,
                pane: OUTPUT,
                row: u64::try_from(i).unwrap_or(u64::MAX),
            },
        );
    }
    if bar > 0 {
        crate::ui::kit::scrollbar::pane_with_view(
            area,
            (index, OUTPUT),
            q.rows.len() as u64,
            fit as u64,
            top as u64,
            frame.buffer_mut(),
            hits,
            theme,
        );
    }
}
