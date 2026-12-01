//! A read-only viewer over one stored exchange held as evidence (UA2): a scan
//! issue's probe, a canary hit. It keeps the whole record, shows the side the
//! user asks for with that side's evidence bytes highlighted and in view,
//! scrolls and selects like any message editor, and hands the exchange's
//! request to Recast or Ritual the way Traffic does (preloaded, never sent).
//!
//! The record arrives through `load_history`; a send asked for before it is in
//! runs when it arrives.

use std::ops::Range;

use hexe_core::findings::Side;
use hexe_core::history::{HistoryId, HistoryRecord};
use hexe_core::http::{HttpMessage, Span};
use hexe_core::net::Target;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::{AppRequest, ToolCx};
use crate::action::Action;
use crate::editor::ViewMode;
use crate::editor::{Editor, EditorOptions, EditorOutcome, EditorView, Overlay, OverlayKind};
use crate::engine::{EngineNotice, RequestId};
use crate::theme::Theme;
use crate::toast::ToastLevel;

/// Message bytes over this are shown cut (the whole request is still sent).
const VIEW_CAP: usize = 256 * 1024;

/// Where the exchange's request goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendTo {
    /// A new Recast tab.
    Recast,
    /// A new Ritual tab, the request-side evidence as its position.
    Ritual,
}

/// What a notice did to the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loaded {
    /// Not this viewer's reply.
    NotMine,
    /// The record is in and shown.
    Shown,
    /// The row is gone or could not be read.
    Failed,
}

/// The viewer.
#[derive(Debug)]
pub struct EvidenceView {
    editor: Editor,
    record: Option<Box<HistoryRecord>>,
    /// The row asked for (shown or loading).
    want: Option<HistoryId>,
    /// The load in flight.
    req: Option<RequestId>,
    side: Side,
    /// The evidence bytes, at most one range per side.
    marks: Vec<(Side, Span)>,
    /// Scroll the mark into view again once the pane's size is known.
    reveal: bool,
    /// A send asked for before the record arrived.
    after: Option<SendTo>,
}

impl Default for EvidenceView {
    fn default() -> Self {
        let editor = Editor::new(HttpMessage::request(Vec::new())).with_options(EditorOptions {
            read_only: true,
            mode: ViewMode::Http,
            ..EditorOptions::default()
        });
        Self {
            editor,
            record: None,
            want: None,
            req: None,
            side: Side::Response,
            marks: Vec::new(),
            reveal: false,
            after: None,
        }
    }
}

impl EvidenceView {
    /// Shows row `id` on `side`, `marks` highlighted (loads it when it is not
    /// the record at hand).
    pub fn show(&mut self, id: HistoryId, side: Side, marks: Vec<(Side, Span)>, cx: &ToolCx) {
        self.side = side;
        self.marks = marks;
        let same = self.want == Some(id);
        if !same {
            self.after = None;
        }
        self.want = Some(id);
        if self.loaded() == Some(id) {
            self.apply();
            return;
        }
        // A load of this row already in flight answers it (no second read).
        if same && self.req.is_some() {
            return;
        }
        self.req = cx.engine().map(|e| e.load_history(id));
    }

    /// Puts `rec` in as if its load had answered (tests).
    #[cfg(test)]
    pub fn put(&mut self, rec: HistoryRecord) {
        self.want = Some(rec.summary.id);
        self.req = None;
        self.record = Some(Box::new(rec));
        self.apply();
    }

    /// Forgets what it shows.
    pub fn clear(&mut self) {
        self.record = None;
        self.want = None;
        self.req = None;
        self.marks.clear();
        self.reveal = false;
        self.after = None;
        self.editor.set_message(HttpMessage::request(Vec::new()));
        self.editor.set_overlays(Vec::new());
    }

    /// Switches to `side` of the same exchange.
    pub fn set_side(&mut self, side: Side) {
        self.side = side;
        self.apply();
    }

    /// Adds (or replaces) the mark on `side`.
    pub fn set_mark(&mut self, side: Side, span: Span) {
        self.marks.retain(|(s, _)| *s != side);
        self.marks.push((side, span));
        if side == self.side {
            self.apply();
        }
    }

    /// The row asked for (shown or loading), if any.
    pub fn wants(&self) -> Option<HistoryId> {
        self.want
    }

    /// Pretends a load of `id` is in flight as request `req` (tests).
    #[cfg(test)]
    pub fn pretend_loading(&mut self, id: HistoryId, req: RequestId) {
        self.want = Some(id);
        self.req = Some(req);
    }

    /// Where the shown side's mark starts when it lies past the bytes the
    /// viewer holds (a message over the 256 KiB view cap), to say so.
    pub fn mark_past_view(&self) -> Option<usize> {
        let rec = self.record()?;
        let full = match self.side {
            Side::Request => rec.request.len(),
            Side::Response => rec.response.as_ref().map_or(0, HttpMessage::len),
        };
        let m = self.mark(self.side)?;
        (full > VIEW_CAP && m.start < full && m.end > self.editor.message().len())
            .then_some(m.start)
    }

    /// The view cap, in KiB (for the past-the-view note).
    pub const VIEW_CAP_KIB: usize = VIEW_CAP / 1024;

    /// The side shown.
    pub fn side(&self) -> Side {
        self.side
    }

    /// The row whose record is shown, once it is in.
    pub fn loaded(&self) -> Option<HistoryId> {
        self.record
            .as_ref()
            .map(|r| r.summary.id)
            .filter(|id| Some(*id) == self.want)
    }

    /// The record shown, once it is in.
    pub fn record(&self) -> Option<&HistoryRecord> {
        self.loaded()?;
        self.record.as_deref()
    }

    /// The mark on `side`, if any.
    pub fn mark(&self, side: Side) -> Option<Span> {
        self.marks.iter().find(|(s, _)| *s == side).map(|(_, m)| *m)
    }

    /// The message editor.
    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// True while a load is in flight.
    pub fn loading(&self) -> bool {
        self.req.is_some()
    }

    /// Takes a `HistoryRecord` reply; the other notices are not its own.
    pub fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) -> Loaded {
        let EngineNotice::HistoryRecord { request, result } = notice else {
            return Loaded::NotMine;
        };
        if self.req != Some(*request) {
            return Loaded::NotMine;
        }
        self.req = None;
        match result {
            Ok(Some(record)) if Some(record.summary.id) == self.want => {
                self.record = Some(record.clone());
                self.apply();
                if let Some(to) = self.after.take() {
                    self.send(to, cx);
                }
                Loaded::Shown
            }
            _ => {
                if self.after.take().is_some() {
                    cx.toast("That request is no longer in history", ToastLevel::Info);
                }
                Loaded::Failed
            }
        }
    }

    /// Hands the exchange's request to Recast or Ritual (never sent), now or
    /// when the record arrives. False when there is nothing to send.
    pub fn send(&mut self, to: SendTo, cx: &mut ToolCx) -> bool {
        let Some(rec) = self.record() else {
            if self.want.is_some() && self.req.is_some() {
                self.after = Some(to);
                return true;
            }
            return false;
        };
        let request = rec.request.clone();
        let s = &rec.summary;
        let target = Target::new(s.scheme, s.host.clone(), s.port);
        let positions: Vec<Range<usize>> = self
            .mark(Side::Request)
            .filter(|m| m.end <= request.len() && m.start < m.end)
            .map(|m| m.start..m.end)
            .into_iter()
            .collect();
        cx.request(match to {
            SendTo::Recast => AppRequest::SendToRecast { request, target },
            SendTo::Ritual => AppRequest::SendToRitual {
                request,
                target,
                positions,
            },
        });
        true
    }

    /// Feeds the editor an action (caret, scrolling, selection, copy); true
    /// when it took it.
    pub fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        if self.record().is_none() {
            return false;
        }
        match self.editor.handle(action) {
            EditorOutcome::Ignored => false,
            EditorOutcome::Handled | EditorOutcome::Edited => true,
            EditorOutcome::Rejected(r) => {
                cx.toast(r.message(), ToastLevel::Info);
                true
            }
        }
    }

    /// The wheel over the viewer.
    pub fn scroll(&mut self, wheel: &Action) {
        if self.record().is_some() {
            let _ = self.editor.handle(wheel);
        }
    }

    /// A click in the viewer puts the caret there.
    pub fn point_at(&mut self, column: u16, row: u16) {
        if self.record().is_some() {
            self.editor.point_at(column, row);
        }
    }

    /// The layout the last frame drew it in (scrolls the mark into view once
    /// after a new message, when the pane's size was not known yet). True
    /// when it scrolled (the host redraws once).
    pub fn set_layout(&mut self, view: EditorView) -> bool {
        self.editor.set_view(view);
        if !std::mem::take(&mut self.reveal) {
            return false;
        }
        self.reveal_mark();
        true
    }

    /// Draws the editor into `area`; the caller notes the returned view.
    pub fn render(&self, area: Rect, buf: &mut Buffer, theme: &Theme, focused: bool) -> EditorView {
        self.editor.render(area, buf, theme, focused)
    }

    /// Puts the shown side's message in the editor with its mark.
    fn apply(&mut self) {
        let Some(rec) = self.record() else {
            return;
        };
        let msg = match self.side {
            Side::Request => Some(&rec.request),
            Side::Response => rec.response.as_ref(),
        };
        let msg = msg.map_or_else(|| HttpMessage::response(Vec::new()), cut);
        let len = msg.len();
        self.editor.set_message(msg);
        let overlays = self
            .mark(self.side)
            .filter(|m| m.start < m.end && m.end <= len)
            .map(|span| Overlay {
                span,
                kind: OverlayKind::Match,
            })
            .into_iter()
            .collect();
        self.editor.set_overlays(overlays);
        self.reveal_mark();
        self.reveal = true;
    }

    /// The caret onto the shown side's mark (scrolled into view).
    fn reveal_mark(&mut self) {
        let at = self
            .mark(self.side)
            .filter(|m| m.start <= self.editor.message().len())
            .map_or(0, |m| m.start);
        self.editor.set_cursor(at);
    }
}

/// Caps a message to [`VIEW_CAP`] bytes for the viewer.
fn cut(msg: &HttpMessage) -> HttpMessage {
    let bytes = msg.as_bytes();
    match bytes.get(..VIEW_CAP) {
        Some(head) if bytes.len() > VIEW_CAP => HttpMessage::new(msg.kind(), head.to_vec()),
        _ => msg.clone(),
    }
}

/// Where a scan probe's payload sits in its request: the bytes that differ
/// from the template `base` around the insertion `point` (the template's
/// bytes before and after the point are kept as they were). `None` when the
/// probe is not a plain one-point edit of `base` (a sequence step, a
/// rewritten request).
pub fn payload_span(base: &[u8], point: Span, probe: &[u8]) -> Option<Span> {
    let tail = base.get(point.end..)?;
    let head = base.get(..point.start)?;
    if !probe.ends_with(tail) {
        return None;
    }
    let end = probe.len().checked_sub(tail.len())?;
    let start = if probe.starts_with(head) {
        point.start
    } else {
        // A body point after a `Content-Length` the probe rewrote: the same
        // offset into the body.
        let body = |m: &[u8]| m.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
        let (b0, p0) = (body(base)?, body(probe)?);
        p0.checked_add(point.start.checked_sub(b0)?)?
    };
    (start < end).then(|| Span::new(start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_payload_span_is_the_edited_middle() {
        let base = b"GET /search?q=shoe&sort=name HTTP/1.1\r\nHost: a\r\n\r\n";
        let point = Span::new(14, 18);
        let probe = b"GET /search?q=hexe%3C%3E&sort=name HTTP/1.1\r\nHost: a\r\n\r\n";
        let s = payload_span(base, point, probe).expect("span");
        assert_eq!(&probe[s.start..s.end], b"hexe%3C%3E");
    }

    #[test]
    fn a_body_point_after_a_new_content_length_keeps_its_body_offset() {
        let base = b"POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\nq=abc";
        let point = Span::new(base.len() - 3, base.len());
        let probe = b"POST / HTTP/1.1\r\nContent-Length: 15\r\n\r\nq=abcdefghijklm";
        let s = payload_span(base, point, probe).expect("span");
        assert_eq!(&probe[s.start..s.end], b"abcdefghijklm");
    }

    fn rec(id: i64, req: &[u8], resp: &[u8]) -> HistoryRecord {
        HistoryRecord {
            summary: crate::tools::logger::tests::row(id),
            request: HttpMessage::request(req.to_vec()),
            response: Some(HttpMessage::response(resp.to_vec())),
        }
    }

    fn reply(request: RequestId, r: HistoryRecord) -> EngineNotice {
        EngineNotice::HistoryRecord {
            request,
            result: Ok(Some(Box::new(r))),
        }
    }

    fn recast_requests(cx: &mut ToolCx) -> Vec<Vec<u8>> {
        cx.take_requests()
            .into_iter()
            .filter_map(|r| match r {
                AppRequest::SendToRecast { request, .. } => Some(request.as_bytes().to_vec()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_reply_for_a_row_no_longer_wanted_is_not_shown_and_does_not_send() {
        let mut v = EvidenceView::default();
        let mut cx = ToolCx::new(None);
        v.pretend_loading(HistoryId(1), 10);
        // A send before the record is in waits for it.
        assert!(v.send(SendTo::Recast, &mut cx));
        // The selection moves on to row 2 before row 1 answers.
        v.show(HistoryId(2), Side::Response, Vec::new(), &cx);
        v.pretend_loading(HistoryId(2), 11);
        let old = reply(
            10,
            rec(1, b"GET /one HTTP/1.1\r\n\r\n", b"HTTP/1.1 200 OK\r\n\r\n"),
        );
        assert_eq!(v.on_engine(&old, &mut cx), Loaded::NotMine);
        assert_eq!(v.loaded(), None);
        let new = reply(
            11,
            rec(2, b"GET /two HTTP/1.1\r\n\r\n", b"HTTP/1.1 200 OK\r\n\r\n"),
        );
        assert_eq!(v.on_engine(&new, &mut cx), Loaded::Shown);
        assert_eq!(v.loaded(), Some(HistoryId(2)));
        // The send asked for row 1 was dropped with the selection change.
        assert!(recast_requests(&mut cx).is_empty());
    }

    #[test]
    fn showing_a_row_already_loading_does_not_read_it_again() {
        let mut v = EvidenceView::default();
        let cx = ToolCx::new(None);
        v.pretend_loading(HistoryId(1), 10);
        v.show(HistoryId(1), Side::Response, Vec::new(), &cx);
        assert!(v.loading(), "the read in flight is kept, none started");
        // Another row does start a read (none without an engine).
        v.show(HistoryId(2), Side::Response, Vec::new(), &cx);
        assert!(!v.loading());
    }

    #[test]
    fn a_match_past_the_view_cap_is_named() {
        let mut v = EvidenceView::default();
        let mut body = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        body.resize(VIEW_CAP + 4096, b'a');
        v.put(rec(5, b"GET / HTTP/1.1\r\n\r\n", &body));
        v.set_mark(Side::Response, Span::new(VIEW_CAP + 100, VIEW_CAP + 110));
        assert_eq!(v.mark_past_view(), Some(VIEW_CAP + 100));
        v.set_mark(Side::Response, Span::new(20, 30));
        assert_eq!(v.mark_past_view(), None);
    }

    #[test]
    fn a_queued_send_goes_out_with_the_row_it_was_asked_for() {
        let mut v = EvidenceView::default();
        let mut cx = ToolCx::new(None);
        v.pretend_loading(HistoryId(3), 12);
        assert!(v.send(SendTo::Recast, &mut cx));
        assert!(
            recast_requests(&mut cx).is_empty(),
            "nothing before the record"
        );
        let r = reply(
            12,
            rec(
                3,
                b"GET /three HTTP/1.1\r\n\r\n",
                b"HTTP/1.1 200 OK\r\n\r\n",
            ),
        );
        assert_eq!(v.on_engine(&r, &mut cx), Loaded::Shown);
        assert_eq!(
            recast_requests(&mut cx),
            vec![b"GET /three HTTP/1.1\r\n\r\n".to_vec()]
        );
    }

    #[test]
    fn hostile_marks_and_huge_binary_bodies_never_panic() {
        let mut v = EvidenceView::default();
        let mut cx = ToolCx::new(None);
        let mut body = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        body.extend((0..(VIEW_CAP + 4096)).map(|i| (i % 256) as u8));
        let req = b"GET /\xff\x00\x1b[2J HTTP/1.1\r\n\r\n";
        v.put(rec(4, req, &body));
        // Out of range, past the view cap, inverted and empty marks.
        for span in [
            Span::new(usize::MAX - 1, usize::MAX),
            Span::new(VIEW_CAP + 10, VIEW_CAP + 20),
            Span::new(5, 5),
        ] {
            v.set_mark(Side::Response, span);
            v.set_mark(Side::Request, span);
            v.set_side(Side::Request);
            v.set_side(Side::Response);
            assert!(v.editor().message().len() <= VIEW_CAP);
        }
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 6));
        let _ = v.render(buf.area, &mut buf, &Theme::default(), true);
        // The whole request is still what is sent, positions dropped when
        // out of range.
        v.set_mark(Side::Request, Span::new(3, 999));
        assert!(v.send(SendTo::Ritual, &mut cx));
        match cx.take_requests().as_slice() {
            [AppRequest::SendToRitual {
                request, positions, ..
            }] => {
                assert_eq!(request.as_bytes(), req);
                assert!(positions.is_empty());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_unrelated_probe_has_no_span() {
        let base = b"GET /a HTTP/1.1\r\n\r\n";
        assert_eq!(payload_span(base, Span::new(5, 6), b"PUT /zzz"), None);
        assert_eq!(payload_span(base, Span::new(5, 99), base), None);
    }
}
