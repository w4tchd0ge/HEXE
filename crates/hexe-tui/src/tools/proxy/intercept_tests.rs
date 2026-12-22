//! Intercept view tests (B3): the queue model against a fake intercept
//! queue, the app's no-auto-switch rule, and rendering snapshots.

use std::cell::{Cell, RefCell};
use std::time::{Duration, UNIX_EPOCH};

use hexe_core::http::{HttpMessage, MessageKind};
use hexe_core::intercept::{
    forward_length_update, InterceptAction, InterceptError, InterceptId, InterceptKind,
    InterceptSummary, LengthUpdate,
};
use hexe_core::net::{parse_authority, Scheme, Target};
use hexe_core::proxy::ExchangeId;
use ratatui::backend::TestBackend;
use ratatui::Terminal;

use super::actions::InterceptCmd;
use super::intercept::{framing_warning, target_of, InterceptApi, MESSAGE, QUEUE};
use super::*;
use crate::action::MouseAt;
use crate::app::AppState;
use crate::engine::notice::Snapshot;
use crate::keymap::Keymap;
use crate::tools::tab::TabId;
use crate::tools::Handled;

// ---- fake queue -----------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Call {
    Forward(InterceptId, Option<Vec<u8>>),
    Drop(InterceptId),
    Toggle(bool),
    Responses(bool),
}

/// An in-memory intercept queue that records every call.
#[derive(Debug, Default)]
struct Fake {
    enabled: Cell<bool>,
    responses: Cell<bool>,
    queue: RefCell<Vec<(InterceptSummary, HttpMessage)>>,
    calls: RefCell<Vec<Call>>,
    /// `[proxy] intercept_update_content_length = false`.
    length_off: Cell<bool>,
}

impl Fake {
    fn on() -> Self {
        let f = Self::default();
        f.enabled.set(true);
        f
    }

    fn take(&self) -> Vec<Call> {
        std::mem::take(&mut *self.calls.borrow_mut())
    }

    fn remove(&self, id: InterceptId) -> bool {
        let mut q = self.queue.borrow_mut();
        let before = q.len();
        q.retain(|(s, _)| s.id != id);
        q.len() != before
    }
}

impl InterceptApi for Fake {
    fn is_enabled(&self) -> bool {
        self.enabled.get()
    }
    fn toggle(&self) -> bool {
        let on = !self.enabled.get();
        self.enabled.set(on);
        if !on {
            self.queue.borrow_mut().clear();
        }
        self.calls.borrow_mut().push(Call::Toggle(on));
        on
    }
    fn intercepts_responses(&self) -> bool {
        self.responses.get()
    }
    fn set_intercept_responses(&self, on: bool) {
        self.responses.set(on);
        self.calls.borrow_mut().push(Call::Responses(on));
    }
    fn pending(&self) -> Vec<InterceptSummary> {
        self.queue.borrow().iter().map(|(s, _)| s.clone()).collect()
    }
    fn get(&self, id: InterceptId) -> Option<HttpMessage> {
        self.queue
            .borrow()
            .iter()
            .find(|(s, _)| s.id == id)
            .map(|(_, m)| m.clone())
    }
    fn forward(
        &self,
        id: InterceptId,
        edited: Option<HttpMessage>,
    ) -> Result<Option<LengthUpdate>, InterceptError> {
        if edited.as_ref().is_some_and(HttpMessage::is_empty) {
            return Err(InterceptError::EmptyEdit(id));
        }
        let method = self
            .queue
            .borrow()
            .iter()
            .find(|(s, _)| s.id == id)
            .map(|(s, _)| s.method.clone());
        if !self.remove(id) {
            return Err(InterceptError::NotQueued(id));
        }
        // What the engine reports (its rewrite is tested in core); the
        // call records the bytes the view handed over.
        let update = edited
            .as_ref()
            .filter(|_| !self.length_off.get())
            .and_then(|m| forward_length_update(m, method.as_deref().unwrap_or("")));
        let bytes = edited.map(|m| m.as_bytes().to_vec());
        self.calls.borrow_mut().push(Call::Forward(id, bytes));
        Ok(update)
    }
    fn drop(&self, id: InterceptId) -> Result<(), InterceptError> {
        if !self.remove(id) {
            return Err(InterceptError::NotQueued(id));
        }
        self.calls.borrow_mut().push(Call::Drop(id));
        Ok(())
    }
}

// ---- helpers --------------------------------------------------------------

const LOGIN: &[u8] =
    b"POST /login HTTP/1.1\r\nHost: example.com\r\nContent-Length: 12\r\n\r\nuser=alice&x";

fn get(path: &str) -> HttpMessage {
    HttpMessage::request(
        format!("GET {path} HTTP/1.1\r\nHost: example.com\r\nUser-Agent: hexe-test\r\n\r\n")
            .into_bytes(),
    )
}

/// The target a proxy would have for `url` (plain `http://example.com` if
/// it is not one).
fn url_target(url: &str) -> Target {
    let parsed = url.split_once("://").and_then(|(scheme, rest)| {
        let scheme = Scheme::from_bytes(scheme.as_bytes())?;
        let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        let (host, port) = parse_authority(authority.as_bytes(), scheme.default_port())?;
        Some(Target::new(scheme, host, port))
    });
    parsed.unwrap_or_else(|| Target::new(Scheme::Http, "example.com", 80))
}

fn summary(id: u64, kind: InterceptKind, msg: &HttpMessage, url: &str) -> InterceptSummary {
    let method = match kind {
        InterceptKind::Request => msg
            .request_line()
            .map(|l| msg.span_text(l.method).into_owned())
            .unwrap_or_default(),
        InterceptKind::Response => "GET".to_owned(),
        InterceptKind::WsToServer | InterceptKind::WsToClient => "text".to_owned(),
    };
    InterceptSummary {
        id: InterceptId(id),
        kind,
        exchange_id: ExchangeId(id),
        client_addr: std::net::SocketAddr::from(([127, 0, 0, 1], 50_000 + id as u16)),
        method,
        url: url.to_owned(),
        host: "example.com".to_owned(),
        target: url_target(url),
        status: msg.status_code(),
        length: msg.len(),
        queued_at: UNIX_EPOCH + Duration::from_secs(1_700_000_000 + id),
        rewritten_by: Vec::new(),
    }
}

fn cx() -> ToolCx {
    ToolCx::default()
}

/// Parks `msg` in the fake and tells the view, as the engine would.
fn park(p: &mut Proxy, fake: &Fake, s: InterceptSummary, msg: HttpMessage) -> Vec<AppRequest> {
    fake.queue.borrow_mut().push((s.clone(), msg));
    let pending = fake.queue.borrow().len();
    let mut cx = cx();
    p.intercept.on_notice(
        &EngineNotice::InterceptQueued {
            summary: Box::new(s),
            pending,
        },
        Some(fake),
        &mut cx,
    );
    cx.take_requests()
}

fn park_get(p: &mut Proxy, fake: &Fake, id: u64, path: &str) {
    let msg = get(path);
    let s = summary(
        id,
        InterceptKind::Request,
        &msg,
        &format!("http://example.com{path}"),
    );
    park(p, fake, s, msg);
}

/// The proxy showing the intercept view, intercept on.
fn shown(fake: &Fake) -> Proxy {
    let mut p = Proxy::default();
    let mut cx = cx();
    p.intercept.attach(fake, &mut cx);
    p.handle_apis(
        &Action::Intercept(InterceptCmd::ShowIntercept),
        None,
        Some(fake),
        &mut cx,
    );
    p
}

fn act(p: &mut Proxy, fake: &Fake, action: Action) -> (Handled, Vec<AppRequest>) {
    let mut cx = cx();
    let h = p.handle_apis(&action, None, Some(fake), &mut cx);
    (h, cx.take_requests())
}

fn toasts(reqs: &[AppRequest]) -> Vec<String> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) | AppRequest::ToastWithKeys(t, _) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn typed(text: &str) -> Vec<Action> {
    text.chars()
        .map(|c| Action::Key(KeyChord::new(Mods::NONE, Key::Char(c))))
        .collect()
}

fn press(p: &mut Proxy, fake: &Fake, key: Key) {
    act(p, fake, Action::Key(KeyChord::new(Mods::NONE, key)));
}

fn type_text(p: &mut Proxy, fake: &Fake, text: &str) {
    for a in typed(text) {
        act(p, fake, a);
    }
}

fn row_click(row: u64, double: bool) -> Action {
    let at = MouseAt {
        column: 5,
        row: 20,
        target: Some(HitTarget::Row {
            tool: TabId(1),
            pane: QUEUE,
            row,
        }),
        mods: Mods::NONE,
    };
    if double {
        Action::DoubleClick(at)
    } else {
        Action::Click(at)
    }
}

// ---- model ----------------------------------------------------------------

#[test]
fn the_head_is_shown_and_an_unmodified_forward_passes_none() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    assert_eq!(p.intercept.current(), Some(InterceptId(1)));
    assert_eq!(p.intercept.current_index(), Some(0));
    let ed = p.intercept.current_loaded().map(|l| l.is_edited());
    assert_eq!(ed, Some(false), "loaded, unedited");
    assert_eq!(p.focus_chain(), [Context::Editor, Context::Proxy]);

    let (h, reqs) = act(&mut p, &fake, Action::Forward);
    assert_eq!(h, Handled::Yes);
    assert_eq!(fake.take(), [Call::Forward(InterceptId(1), None)]);
    assert_eq!(toasts(&reqs), ["Forwarded GET example.com/a"]);
    // The view moves on to the next item.
    assert_eq!(p.intercept.current(), Some(InterceptId(2)));
    assert_eq!(p.intercept.queue().len(), 1);
}

#[test]
fn an_edit_is_forwarded_as_exactly_the_edited_bytes() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    // Ln 3 is the User-Agent header; append to its value.
    press(&mut p, &fake, Key::Down);
    press(&mut p, &fake, Key::Down);
    press(&mut p, &fake, Key::End);
    type_text(&mut p, &fake, "-edited");
    assert!(p.intercept.is_edited(InterceptId(1)));
    act(&mut p, &fake, Action::Forward);
    let want = b"GET /a HTTP/1.1\r\nHost: example.com\r\nUser-Agent: hexe-test-edited\r\n\r\n";
    assert_eq!(
        fake.take(),
        [Call::Forward(InterceptId(1), Some(want.to_vec()))]
    );
}

#[test]
fn the_forward_toast_names_the_request_line_that_was_sent() {
    // CQ-5: the whole request was replaced by `lol`; the toast still said
    // `Forwarded edited GET 127.0.0.1:18931/held2`.
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/held2");
    act(&mut p, &fake, Action::SelectAll);
    press(&mut p, &fake, Key::Backspace);
    type_text(&mut p, &fake, "lol");
    let (_, reqs) = act(&mut p, &fake, Action::Forward);
    assert_eq!(
        fake.take(),
        [Call::Forward(InterceptId(1), Some(b"lol".to_vec()))]
    );
    assert_eq!(toasts(&reqs), ["Forwarded edited \"lol\" to example.com"]);

    // An edited request line is named as edited; an edit elsewhere keeps
    // the line; an unedited forward is unchanged.
    let msg = get("/a");
    let s = summary(2, InterceptKind::Request, &msg, "http://example.com/a");
    let sent = |raw: &[u8]| intercept::sent_text(&s, &HttpMessage::request(raw.to_vec()));
    assert_eq!(
        sent(b"POST /b?x=1 HTTP/1.1\r\nHost: example.com\r\n\r\n"),
        "Forwarded edited POST example.com/b?x=1"
    );
    assert_eq!(
        sent(b"GET http://other.test/c HTTP/1.1\r\n\r\n"),
        "Forwarded edited GET other.test/c"
    );
    assert_eq!(
        sent(b"\x1b[2Jx\r\n"),
        format!(
            "Forwarded edited \"{}\" to example.com",
            columns::clean("\u{1b}[2Jx")
        )
    );
    park_get(&mut p, &fake, 3, "/plain");
    let (_, reqs) = act(&mut p, &fake, Action::Forward);
    assert_eq!(toasts(&reqs), ["Forwarded GET example.com/plain"]);
}

#[test]
fn an_edit_undone_is_forwarded_unmodified() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    type_text(&mut p, &fake, "X");
    assert!(p.intercept.is_edited(InterceptId(1)));
    act(&mut p, &fake, Action::Undo);
    assert!(!p.intercept.is_edited(InterceptId(1)));
    act(&mut p, &fake, Action::Forward);
    assert_eq!(fake.take(), [Call::Forward(InterceptId(1), None)]);
}

#[test]
fn drop_closes_the_current_item() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    let (_, reqs) = act(&mut p, &fake, Action::Drop);
    assert_eq!(fake.take(), [Call::Drop(InterceptId(1))]);
    assert_eq!(toasts(&reqs), ["Dropped GET example.com/a"]);
    assert_eq!(p.intercept.current(), None);
    // Nothing left: both keys say so instead of failing silently.
    let (_, reqs) = act(&mut p, &fake, Action::Forward);
    assert_eq!(toasts(&reqs), ["Nothing intercepted"]);
    assert!(fake.take().is_empty());
}

#[test]
fn forward_all_sends_edits_and_keeps_intercept_on() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    park_get(&mut p, &fake, 3, "/c");
    type_text(&mut p, &fake, "X");
    let (_, reqs) = act(&mut p, &fake, Action::Intercept(InterceptCmd::ForwardAll));
    let calls = fake.take();
    assert!(
        matches!(
            calls.as_slice(),
            [
                Call::Forward(InterceptId(1), Some(b)),
                Call::Forward(InterceptId(2), None),
                Call::Forward(InterceptId(3), None),
            ] if b.starts_with(b"XGET /a")
        ),
        "{calls:?}"
    );
    assert_eq!(toasts(&reqs), ["Forwarded 3 messages"]);
    assert!(p.intercept.queue().is_empty());
    // Intercept stays on (UX request 1): the next request is held again.
    assert!(p.intercept.enabled());
    assert!(fake.enabled.get());
    park_get(&mut p, &fake, 4, "/d");
    assert_eq!(p.intercept.current(), Some(InterceptId(4)));

    // With nothing queued it says so and sends nothing.
    act(&mut p, &fake, Action::Forward);
    let (_, reqs) = act(&mut p, &fake, Action::Intercept(InterceptCmd::ForwardAll));
    assert_eq!(toasts(&reqs), ["Nothing intercepted"]);
}

#[test]
fn forward_all_releases_only_what_was_listed() {
    // The engine queued item 2 but its notice has not arrived: the user
    // never saw it, so Forward all leaves it.
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    fake.queue.borrow_mut().push((
        summary(
            2,
            InterceptKind::Request,
            &get("/b"),
            "http://example.com/b",
        ),
        get("/b"),
    ));
    act(&mut p, &fake, Action::Intercept(InterceptCmd::ForwardAll));
    assert_eq!(fake.take(), [Call::Forward(InterceptId(1), None)]);
    assert_eq!(fake.pending().len(), 1);
}

#[test]
fn a_late_queued_notice_for_a_released_item_adds_no_row() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    act(&mut p, &fake, Action::Forward);
    // The engine already released it; its (late) queued notice arrives.
    let mut c = cx();
    let msg = get("/a");
    p.intercept.on_notice(
        &EngineNotice::InterceptQueued {
            summary: Box::new(summary(
                1,
                InterceptKind::Request,
                &msg,
                "http://example.com/a",
            )),
            pending: 0,
        },
        Some(&fake),
        &mut c,
    );
    assert!(p.intercept.queue().is_empty());
}

#[test]
fn the_forward_all_button_does_nothing_once_the_queue_changed() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    let drawn = p.intercept.generation();
    // A new message arrives between press and release.
    park_get(&mut p, &fake, 2, "/b");
    act(
        &mut p,
        &fake,
        Action::Intercept(InterceptCmd::ForwardAllAt(drawn)),
    );
    assert!(fake.take().is_empty());
    assert_eq!(p.intercept.queue().len(), 2);
    // Drawn at the current generation, it fires.
    let now = p.intercept.generation();
    act(
        &mut p,
        &fake,
        Action::Intercept(InterceptCmd::ForwardAllAt(now)),
    );
    assert_eq!(fake.take().len(), 2);
}

#[test]
fn the_intercept_button_sets_the_state_it_was_drawn_for() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    // Drawn as "Intercept is on" (sets off), but Ctrl+T already turned it
    // off before the release: nothing happens.
    act(&mut p, &fake, Action::ToggleIntercept);
    fake.take();
    act(
        &mut p,
        &fake,
        Action::Intercept(InterceptCmd::SetEnabled(false)),
    );
    assert!(fake.take().is_empty());
    assert!(!fake.enabled.get());
    // Drawn as "Intercept is off": turns it on.
    act(
        &mut p,
        &fake,
        Action::Intercept(InterceptCmd::SetEnabled(true)),
    );
    assert_eq!(fake.take(), [Call::Toggle(true)]);
    // Without an engine the app's remembered wish is toggled instead.
    let mut p = Proxy::default();
    let mut c = cx();
    let h = p.handle_apis(
        &Action::Intercept(InterceptCmd::SetEnabled(true)),
        None,
        None,
        &mut c,
    );
    assert_eq!(h, Handled::Instead(Action::ToggleIntercept));
}

#[test]
fn a_head_that_vanishes_advances_and_says_the_edit_was_discarded() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    type_text(&mut p, &fake, "X");
    // The client went away: the engine removes it and says why.
    fake.remove(InterceptId(1));
    let mut c = cx();
    p.intercept.on_notice(
        &EngineNotice::InterceptResolved {
            id: InterceptId(1),
            action: InterceptAction::ClientGone,
            pending: 1,
        },
        Some(&fake),
        &mut c,
    );
    assert_eq!(
        toasts(&c.take_requests()),
        ["Edits discarded · the client disconnected"]
    );
    assert_eq!(p.intercept.current(), Some(InterceptId(2)));
    assert!(p.intercept.current_loaded().is_some(), "next one loaded");

    // An unedited item timing out goes quietly.
    fake.remove(InterceptId(2));
    p.intercept.on_notice(
        &EngineNotice::InterceptResolved {
            id: InterceptId(2),
            action: InterceptAction::TimedOut,
            pending: 0,
        },
        Some(&fake),
        &mut c,
    );
    assert!(c.take_requests().is_empty());
    assert_eq!(p.intercept.current(), None);
}

#[test]
fn a_timed_out_edit_says_it_went_unmodified() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    type_text(&mut p, &fake, "X");
    fake.remove(InterceptId(1));
    let mut c = cx();
    p.intercept.on_notice(
        &EngineNotice::InterceptResolved {
            id: InterceptId(1),
            action: InterceptAction::TimedOut,
            pending: 0,
        },
        Some(&fake),
        &mut c,
    );
    assert_eq!(
        toasts(&c.take_requests()),
        ["Edits discarded · timed out, sent unmodified"]
    );
}

#[test]
fn a_resync_reconciles_with_the_engine() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    type_text(&mut p, &fake, "X");
    // Notices were dropped: item 1 left, items 2 and 3 arrived unseen.
    fake.remove(InterceptId(1));
    for (id, path) in [(2, "/b"), (3, "/c")] {
        let msg = get(path);
        let s = summary(id, InterceptKind::Request, &msg, path);
        fake.queue.borrow_mut().push((s, msg));
    }
    let mut c = cx();
    p.intercept.on_notice(
        &EngineNotice::Resync(Snapshot {
            pending: 2,
            intercept: true,
            ..Snapshot::default()
        }),
        Some(&fake),
        &mut c,
    );
    assert_eq!(
        toasts(&c.take_requests()),
        ["Edits discarded · the message left the queue"]
    );
    let ids: Vec<u64> = p.intercept.queue().iter().map(|s| s.id.0).collect();
    assert_eq!(ids, [2, 3]);
    assert_eq!(p.intercept.current(), Some(InterceptId(2)));
}

#[test]
fn an_item_picked_in_pending_is_forwarded_out_of_order() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    park_get(&mut p, &fake, 3, "/c");
    // Click the third row: it becomes current, the list keeps focus.
    act(&mut p, &fake, row_click(2, false));
    assert_eq!(p.panes().focus(), QUEUE);
    assert_eq!(p.intercept.current(), Some(InterceptId(3)));
    // Keyboard: up one row.
    act(&mut p, &fake, Action::ScrollUp);
    assert_eq!(p.intercept.current(), Some(InterceptId(2)));
    act(&mut p, &fake, Action::Forward);
    assert_eq!(fake.take(), [Call::Forward(InterceptId(2), None)]);
    // The next one after it is current now; the head is still waiting.
    assert_eq!(p.intercept.current(), Some(InterceptId(3)));
    let ids: Vec<u64> = p.intercept.queue().iter().map(|s| s.id.0).collect();
    assert_eq!(ids, [1, 3]);
    // Double-click opens the message for editing.
    act(&mut p, &fake, row_click(0, true));
    assert_eq!(p.intercept.current(), Some(InterceptId(1)));
    assert_eq!(p.panes().focus(), MESSAGE);
}

#[test]
fn edits_survive_switching_between_items() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    type_text(&mut p, &fake, "X");
    act(&mut p, &fake, row_click(1, false));
    act(&mut p, &fake, row_click(0, true));
    assert!(p.intercept.is_edited(InterceptId(1)));
    act(&mut p, &fake, Action::Forward);
    let calls = fake.take();
    assert!(
        matches!(calls.as_slice(), [Call::Forward(InterceptId(1), Some(b))] if b.starts_with(b"XGET")),
        "{calls:?}"
    );
}

#[test]
fn a_button_drawn_for_a_gone_item_forwards_nothing_else() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    fake.remove(InterceptId(1));
    let (_, reqs) = act(
        &mut p,
        &fake,
        Action::Intercept(InterceptCmd::ForwardItem(InterceptId(1))),
    );
    assert_eq!(toasts(&reqs), ["That message already left the queue"]);
    assert!(fake.take().is_empty(), "item 2 is untouched");
    assert_eq!(p.intercept.current(), Some(InterceptId(2)));
}

#[test]
fn ctrl_t_round_trips_and_off_sends_edits_first() {
    let fake = Fake::default();
    let mut p = shown(&fake);
    assert!(!p.intercept.enabled());
    act(&mut p, &fake, Action::ToggleIntercept);
    assert!(p.intercept.enabled());
    assert_eq!(fake.take(), [Call::Toggle(true)]);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    type_text(&mut p, &fake, "X");
    let (_, reqs) = act(&mut p, &fake, Action::ToggleIntercept);
    let calls = fake.take();
    assert!(
        matches!(
            calls.as_slice(),
            [Call::Forward(InterceptId(1), Some(_)), Call::Toggle(false)]
        ),
        "{calls:?}"
    );
    // UX-03-03 #4: names what turning it off forwarded.
    assert_eq!(
        toasts(&reqs),
        ["Intercept off · 2 held forwarded, 1 edited · {lens.traffic} shows it"]
    );
    assert!(!p.intercept.enabled());
    assert!(p.intercept.queue().is_empty());
    // Without an engine the app keeps the wish: the tool passes.
    let mut c = cx();
    let h = p.handle_apis(&Action::ToggleIntercept, None, None, &mut c);
    assert_eq!(h, Handled::No);
}

#[test]
fn responses_toggle_and_send_to_recast() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    act(
        &mut p,
        &fake,
        Action::Intercept(InterceptCmd::ToggleResponses),
    );
    assert!(p.intercept.responses());
    assert_eq!(fake.take(), [Call::Responses(true)]);

    let msg = HttpMessage::request(LOGIN.to_vec());
    let s = summary(
        1,
        InterceptKind::Request,
        &msg,
        "https://example.com:8443/login",
    );
    park(&mut p, &fake, s, msg);
    type_text(&mut p, &fake, "X");
    let (_, reqs) = act(&mut p, &fake, Action::SendToRecast);
    match reqs.as_slice() {
        [AppRequest::SendToRecast { request, target }] => {
            assert!(
                request.as_bytes().starts_with(b"XPOST /login"),
                "current bytes"
            );
            assert_eq!(target.scheme, Scheme::Https);
            assert_eq!(target.host, "example.com");
            assert_eq!(target.port, 8443);
        }
        other => panic!("{other:?}"),
    }
    assert!(fake.take().is_empty(), "never forwards");

    // A response cannot go to Recast.
    let resp = HttpMessage::response(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec());
    let s = summary(
        2,
        InterceptKind::Response,
        &resp,
        "https://example.com:8443/login",
    );
    park(&mut p, &fake, s, resp);
    act(&mut p, &fake, row_click(1, false));
    let (_, reqs) = act(&mut p, &fake, Action::SendToRecast);
    assert_eq!(
        toasts(&reqs),
        ["A response · send its request from history"]
    );
}

#[test]
fn framing_mismatch_is_named() {
    let ok = HttpMessage::request(LOGIN.to_vec());
    assert_eq!(framing_warning(&ok, "POST"), None);
    let long = HttpMessage::request(
        b"POST /login HTTP/1.1\r\nHost: example.com\r\nContent-Length: 12\r\n\r\nuser=alice&x&y=1"
            .to_vec(),
    );
    assert_eq!(
        framing_warning(&long, "POST").as_deref(),
        Some("Content-Length 12 ≠ body 16 · connection will close")
    );
    let no_cl = HttpMessage::request(b"POST / HTTP/1.1\r\nHost: a\r\n\r\nabc".to_vec());
    assert_eq!(
        framing_warning(&no_cl, "POST").as_deref(),
        Some("Body of 3 B without Content-Length · connection will close")
    );
    let bad = HttpMessage::request(b"POST / HTTP/1.1\r\nContent-Length: x\r\n\r\n".to_vec());
    assert_eq!(
        framing_warning(&bad, "POST").as_deref(),
        Some("Content-Length is invalid · connection will close")
    );
    let chunked = HttpMessage::request(
        b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nab".to_vec(),
    );
    assert_eq!(
        framing_warning(&chunked, "POST").as_deref(),
        Some("Chunked body is malformed · connection will close")
    );
    // Responses: read-until-close is normal, HEAD has no body.
    let until_close = HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\nanything".to_vec());
    assert_eq!(framing_warning(&until_close, "GET"), None);
    let head = HttpMessage::response(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello".to_vec());
    assert_eq!(framing_warning(&head, "GET"), None);
    assert_eq!(
        framing_warning(&head, "HEAD").as_deref(),
        Some("Body of 5 B where none is allowed · connection will close")
    );
}

#[test]
fn typing_past_content_length_raises_the_warning() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    let msg = HttpMessage::request(LOGIN.to_vec());
    let s = summary(1, InterceptKind::Request, &msg, "http://example.com/login");
    park(&mut p, &fake, s, msg);
    assert_eq!(
        p.intercept.current_loaded().and_then(|l| l.warning.clone()),
        None
    );
    act(
        &mut p,
        &fake,
        Action::Key(KeyChord::new(
            Mods {
                ctrl: true,
                ..Mods::NONE
            },
            Key::End,
        )),
    );
    type_text(&mut p, &fake, "yz");
    assert_eq!(
        p.intercept
            .current_loaded()
            .and_then(|l| l.warning.clone())
            .as_deref(),
        Some("Content-Length 12 ≠ body 14 · connection will close")
    );
    // Allowed: forwarding sends exactly these bytes.
    act(&mut p, &fake, Action::Forward);
    let calls = fake.take();
    assert!(
        matches!(calls.as_slice(), [Call::Forward(_, Some(b))] if b.ends_with(b"user=alice&xyz")),
        "{calls:?}"
    );
}

#[test]
fn fix_content_length_is_one_visible_undoable_edit() {
    let (fake, mut p) = one_pending();
    // Unedited and matching: nothing to fix, nothing changes.
    let (_, said) = act(&mut p, &fake, Action::FixContentLength);
    assert_eq!(toasts(&said), ["Content-Length already matches the body"]);
    act(
        &mut p,
        &fake,
        Action::Key(KeyChord::new(
            Mods {
                ctrl: true,
                ..Mods::NONE
            },
            Key::End,
        )),
    );
    type_text(&mut p, &fake, "yz");
    let loaded = |p: &Proxy| {
        p.intercept
            .current_loaded()
            .map(|l| (l.warning.is_some(), l.fixable))
    };
    assert_eq!(loaded(&p), Some((true, true)));
    assert_eq!(p.intercept.hints(), super::intercept::HINTS_FIXABLE);
    // From the queue pane too: the message is the only thing it can fix.
    p.intercept.panes_mut().set_focus(QUEUE);
    act(&mut p, &fake, Action::FixContentLength);
    assert_eq!(loaded(&p), Some((false, false)));
    let Some(l) = p.intercept.current_loaded() else {
        panic!("loaded");
    };
    assert_eq!(
        l.editor.message().header_value("content-length"),
        Some(&b"14"[..])
    );
    // Forwarded as shown.
    act(&mut p, &fake, Action::Forward);
    let calls = fake.take();
    assert!(
        matches!(calls.as_slice(), [Call::Forward(_, Some(b))]
            if b.windows(18).any(|w| w == b"Content-Length: 14") && b.ends_with(b"user=alice&xyz")),
        "{calls:?}"
    );
}

/// User request 2026-12-15: with `[proxy] intercept_update_content_length`
/// on (the default) the caveat says what forward will send and the toast
/// names the change; off, the C5 warning and its fix key come back.
#[test]
fn an_edited_length_is_updated_on_forward_and_said() {
    let end = Action::Key(KeyChord::new(
        Mods {
            ctrl: true,
            ..Mods::NONE
        },
        Key::End,
    ));
    let (fake, mut p) = one_pending();
    assert!(p.intercept.auto_length());
    act(&mut p, &fake, end.clone());
    type_text(&mut p, &fake, "yz");
    let l = p.intercept.current_loaded().expect("loaded");
    assert_eq!(
        l.length_update.map(|u| u.note()).as_deref(),
        Some("Content-Length 12 → 14")
    );
    let (_, said) = act(&mut p, &fake, Action::Forward);
    assert_eq!(toasts(&said), ["Forwarded edited · Content-Length 12 → 14"]);

    // Switched off: no update is reported, the plain toast.
    let (fake, mut p) = one_pending();
    fake.length_off.set(true);
    p.intercept.set_auto_length(false);
    act(&mut p, &fake, end);
    type_text(&mut p, &fake, "yz");
    let (_, said) = act(&mut p, &fake, Action::Forward);
    assert!(
        toasts(&said)
            .first()
            .is_some_and(|t| t.starts_with("Forwarded edited POST")),
        "{said:?}"
    );
}

#[test]
fn a_bodiless_response_is_not_offered_the_length_fix() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    let msg = HttpMessage::response(b"HTTP/1.1 204 No Content\r\n\r\n".to_vec());
    let mut s = summary(1, InterceptKind::Response, &msg, "http://example.com/");
    s.method = "GET".to_owned();
    park(&mut p, &fake, s, msg);
    act(
        &mut p,
        &fake,
        Action::Key(KeyChord::new(
            Mods {
                ctrl: true,
                ..Mods::NONE
            },
            Key::End,
        )),
    );
    type_text(&mut p, &fake, "x");
    let Some(l) = p.intercept.current_loaded() else {
        panic!("loaded");
    };
    assert!(l.warning.is_some());
    assert!(!l.fixable);
}

#[test]
fn the_length_fix_leaves_bodiless_responses_alone() {
    // Regression (QA C5): Alt+K reached the editor for any message, so a
    // HEAD or 304 response's Content-Length (the length the full response
    // would have, RFC 9110 §8.6) was "fixed" to 0, and a 204's to 0 too.
    for (raw, method) in [
        (
            &b"HTTP/1.1 200 OK\r\nContent-Length: 1234\r\n\r\n"[..],
            "HEAD",
        ),
        (
            &b"HTTP/1.1 304 Not Modified\r\nContent-Length: 1234\r\n\r\n"[..],
            "GET",
        ),
        (
            &b"HTTP/1.1 204 No Content\r\nContent-Length: 7\r\n\r\n"[..],
            "GET",
        ),
        (
            &b"HTTP/1.1 101 Switching Protocols\r\nContent-Length: 7\r\n\r\n"[..],
            "GET",
        ),
    ] {
        let fake = Fake::on();
        let mut p = shown(&fake);
        let msg = HttpMessage::response(raw.to_vec());
        let mut s = summary(1, InterceptKind::Response, &msg, "http://example.com/");
        s.method = method.to_owned();
        park(&mut p, &fake, s, msg);
        let (h, said) = act(&mut p, &fake, Action::FixContentLength);
        assert_eq!(h, Handled::Yes);
        assert_eq!(
            toasts(&said),
            ["This response has no body · Content-Length unchanged"],
            "{method} {}",
            String::from_utf8_lossy(raw)
        );
        let Some(l) = p.intercept.current_loaded() else {
            panic!("loaded");
        };
        assert_eq!(l.editor.message().as_bytes(), raw);
        assert!(!l.is_edited());
    }
    // A response that may carry a body is still fixed.
    let fake = Fake::on();
    let mut p = shown(&fake);
    let msg = HttpMessage::response(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nhello".to_vec());
    let s = summary(1, InterceptKind::Response, &msg, "http://example.com/");
    park(&mut p, &fake, s, msg);
    act(&mut p, &fake, Action::FixContentLength);
    let Some(l) = p.intercept.current_loaded() else {
        panic!("loaded");
    };
    assert_eq!(
        l.editor.message().header_value("content-length"),
        Some(&b"5"[..])
    );
}

#[test]
fn the_target_is_the_proxys_not_the_urls() {
    // Regression (QA B3): the target used to be parsed from the summary
    // URL. Inside a TLS tunnel an absolute-form request line names any host
    // the client likes, and the SNI override was lost.
    let msg = HttpMessage::request(
        b"GET http://evil.example/ HTTP/1.1\r\nHost: evil.example\r\n\r\n".to_vec(),
    );
    let mut s = summary(1, InterceptKind::Request, &msg, "http://evil.example/");
    let mut tunnel = Target::new(Scheme::Https, "10.0.0.7", 8443);
    tunnel.sni_override = Some("app.example.com".into());
    s.target = tunnel.clone();
    assert_eq!(target_of(&s), tunnel);
    // IPv6 hosts stay unbracketed in the target.
    s.target = Target::new(Scheme::Https, "[::1]", 8443);
    assert_eq!(
        (target_of(&s).host, target_of(&s).port),
        ("::1".into(), 8443)
    );

    // End to end: Send to Recast carries that target.
    let fake = Fake::on();
    let mut p = shown(&fake);
    s.target = tunnel.clone();
    park(&mut p, &fake, s, msg);
    let (_, reqs) = act(&mut p, &fake, Action::SendToRecast);
    match reqs.as_slice() {
        [AppRequest::SendToRecast { target, .. }] => assert_eq!(*target, tunnel),
        other => panic!("{other:?}"),
    }
    let (_, reqs) = act(&mut p, &fake, Action::SendToRitual);
    match reqs.as_slice() {
        [AppRequest::SendToRitual { target, .. }] => assert_eq!(*target, tunnel),
        other => panic!("{other:?}"),
    }
    assert!(fake.take().is_empty(), "never forwards");
}

#[test]
fn the_message_pane_is_text_entry_only_with_a_message() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    assert_eq!(p.focus_chain(), [Context::Proxy], "empty: `?` still helps");
    park_get(&mut p, &fake, 1, "/a");
    assert_eq!(p.focus_chain(), [Context::Editor, Context::Proxy]);
    act(&mut p, &fake, Action::FocusNext);
    assert_eq!(p.focus_chain(), [Context::List, Context::Proxy]);
    assert_eq!(p.focused_title(), "Pending");
    for pane in 0..2 {
        assert!(
            crate::keymap::KNOWN_CHAINS.contains(&p.pane_chain(pane).as_slice()),
            "{pane}"
        );
    }
}

#[test]
fn the_wheel_over_pending_never_changes_the_current_item() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    for i in 1..=12 {
        park_get(&mut p, &fake, i, &format!("/{i}"));
    }
    p.intercept.set_queue_rows(3);
    p.intercept.scroll_queue(6);
    assert_eq!(p.intercept.queue_top(), 6);
    assert_eq!(p.intercept.current(), Some(InterceptId(1)));
    p.intercept.scroll_queue(100);
    assert_eq!(p.intercept.queue_top(), 9, "clamped to the last page");
    p.intercept.scroll_queue(-100);
    assert_eq!(p.intercept.queue_top(), 0);
    // Moving the current item scrolls it into view.
    act(&mut p, &fake, row_click(0, false));
    act(&mut p, &fake, Action::ScrollBottom);
    assert_eq!(p.intercept.current(), Some(InterceptId(12)));
    assert_eq!(p.intercept.queue_top(), 9);
}

// ---- app: no auto-switch ----------------------------------------------------

fn app() -> AppState {
    match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    }
}

fn queued(id: u64) -> EngineNotice {
    let msg = get("/q");
    EngineNotice::InterceptQueued {
        summary: Box::new(summary(
            id,
            InterceptKind::Request,
            &msg,
            "http://example.com/q",
        )),
        pending: 1,
    }
}

#[test]
fn a_queued_message_never_switches_tools_and_says_where_to_look() {
    let mut s = app();
    s.active = ToolId::Recast.tab();
    s.handle_notice(queued(1));
    assert_eq!(s.active, ToolId::Recast.tab(), "focus is never stolen");
    assert_eq!(
        s.toast.as_ref().map(|t| t.text.as_str()),
        Some("Request intercepted · Alt+Shift+I to view")
    );
    // Proxy's own view did not switch either.
    let proxy = &s.tools[ToolId::Proxy.index()];
    assert_eq!(proxy.focused_title(), "HTTP history");

    // In Proxy there is no toast: the strip badge shows the count.
    let mut s = app();
    s.handle_notice(queued(1));
    assert!(s.toast.is_none());

    // The toast's key goes there.
    let mut s = app();
    s.active = ToolId::Transmuter.tab();
    s.apply(Action::Intercept(InterceptCmd::ShowIntercept));
    assert_eq!(s.active, ToolId::Proxy.tab());
    assert_eq!(s.tools[ToolId::Proxy.index()].focused_title(), "Intercept");
}

#[test]
fn forward_from_another_tool_only_says_where_to_go() {
    let toast = |s: &AppState| s.toast.as_ref().map(|t| t.text.clone());
    // Nothing pending: say so.
    let mut s = app();
    s.active = ToolId::Recast.tab();
    s.apply(Action::Forward);
    assert_eq!(toast(&s).as_deref(), Some("Nothing intercepted"));

    s.handle_notice(queued(1));
    // Regression (user decision 2026-12-21): Ctrl+F is Find, in the
    // Recast editor too; it no longer forwards anything. Forward (the
    // palette's, outside Proxy) only points the way.
    let chord = |c: &str| match c.parse::<KeyChord>() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let chain = [Context::Editor, Context::Recast];
    assert_eq!(
        s.keymap.lookup(&chain, &chord("ctrl+f")),
        Some(&Action::Find(crate::action::FindCmd::Open))
    );
    assert_eq!(
        s.keymap.lookup(&chain, &chord("ctrl+space")),
        Some(&Action::CastRequest)
    );
    assert_eq!(
        s.keymap
            .lookup(&[Context::Editor, Context::Proxy], &chord("ctrl+space")),
        Some(&Action::Forward)
    );
    s.apply(Action::Forward);
    assert_eq!(s.active, ToolId::Recast.tab());
    assert_eq!(
        toast(&s).as_deref(),
        Some("Forward is in Proxy · Alt+Shift+I goes there")
    );
    s.apply(Action::Drop);
    assert_eq!(
        toast(&s).as_deref(),
        Some("Drop is in Proxy · Alt+Shift+I goes there")
    );

    // Proxy's HTTP history does not show the message either.
    s.active = ToolId::Proxy.tab();
    s.apply(Action::Forward);
    assert_eq!(
        toast(&s).as_deref(),
        Some("Forward is in Proxy · Alt+Shift+I goes there")
    );

    // Unbound: name the place instead.
    let text = super::intercept::elsewhere_text(&Action::Drop, 2, None);
    assert_eq!(text, "Drop is in Proxy › Intercept");
}

#[test]
fn ctrl_t_toggles_intercept_from_any_tool() {
    let mut s = app();
    s.active = ToolId::Recast.tab();
    s.apply(Action::ToggleIntercept);
    // No engine yet: the wish is remembered and shown.
    assert!(s.proxy.intercept);
    assert_eq!(s.active, ToolId::Recast.tab());
}

#[test]
fn intercepted_toasts_coalesce_without_restarting_the_timer() {
    let mut s = app();
    s.active = ToolId::Recast.tab();
    s.handle_notice(queued(1));
    let first = s.toast.clone();
    let Some(first) = first else {
        panic!("no toast")
    };
    assert_eq!(first.text, "Request intercepted · Alt+Shift+I to view");
    s.handle_notice(queued(2));
    s.handle_notice(queued(3));
    let Some(t) = s.toast.clone() else {
        panic!("no toast")
    };
    assert_eq!(t.text, "3 requests intercepted · Alt+Shift+I to view");
    assert_eq!(t.expires, first.expires, "the timer is not restarted");

    // A response joins: `messages`.
    let resp = HttpMessage::response(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec());
    s.handle_notice(EngineNotice::InterceptQueued {
        summary: Box::new(summary(
            4,
            InterceptKind::Response,
            &resp,
            "http://example.com/q",
        )),
        pending: 4,
    });
    assert_eq!(
        s.toast.as_ref().map(|t| t.text.as_str()),
        Some("4 messages intercepted · Alt+Shift+I to view")
    );

    // Another toast took over: the next message starts a new count.
    s.toast("something else", crate::toast::ToastLevel::Info);
    s.handle_notice(queued(5));
    assert_eq!(
        s.toast.as_ref().map(|t| t.text.as_str()),
        Some("Request intercepted · Alt+Shift+I to view")
    );
}

/// Shell spec section 5: every intercept toast fits 44 cells with the
/// longest labels its keys can have (kitty: `Ctrl+Shift+P`).
#[test]
fn intercept_toasts_fit_in_44_cells_with_the_longest_labels() {
    use super::intercept::{
        elsewhere_text, fixed_toasts, intercepted_text, left_text, TOAST_CELLS,
    };
    let cells = |t: &str| columns::cells(t);
    let max = usize::from(TOAST_CELLS);
    let mut all = fixed_toasts();
    // `Go to Proxy intercept` labels: the default, a long kitty one, none.
    for go in [Some("Alt+Shift+I"), Some("Ctrl+Shift+I"), None] {
        for (req, resp) in [
            (1, 0),
            (0, 1),
            (99, 0),
            (0, 99),
            (50, 49),
            (usize::MAX, 0),
            (0, usize::MAX),
        ] {
            all.push(intercepted_text(req, resp, go));
        }
        for a in [Action::Forward, Action::Drop] {
            all.push(elsewhere_text(&a, 3, go));
        }
    }
    // Forwarded / Dropped with a long host and path.
    let msg = get("/a");
    let mut long = summary(
        1,
        InterceptKind::Request,
        &msg,
        "https://a-very-long-host-name.example.com/some/deep/path?q=1",
    );
    long.method = "PROPFIND".into();
    for verb in ["Forwarded", "Forwarded edited", "Dropped"] {
        all.push(left_text(verb, &long));
    }
    for t in &all {
        assert!(cells(t) <= max, "{t:?} is {} cells", cells(t));
    }
    // The count and the key survive cutting.
    assert_eq!(
        intercepted_text(0, 12, Some("Ctrl+Shift+I")),
        "12 responses intercepted · Ctrl+Shift+I"
    );
    // The path is named, not just the host.
    let s = summary(1, InterceptKind::Request, &msg, "http://example.com/login");
    assert_eq!(
        left_text("Forwarded", &s),
        "Forwarded GET example.com/login"
    );
    let resp = HttpMessage::response(b"HTTP/1.1 302 Found\r\n\r\n".to_vec());
    let r = summary(
        2,
        InterceptKind::Response,
        &resp,
        "http://example.com/login",
    );
    assert_eq!(
        left_text("Dropped", &r),
        "Dropped 302 for GET example.com/login"
    );

    // Proxy has menus now (E3); a pane without one says so, and the
    // copy fits with the kitty palette label.
    let mut s = app();
    s.enhanced_keyboard = true;
    s.apply(Action::ContextMenu);
    assert!(matches!(s.overlay, Some(crate::app::Overlay::Menu(_))));
    s.overlay = None;
    s.apply(Action::SelectTab(ToolId::Dashboard.tab()));
    s.apply(Action::ContextMenu);
    let t = s.toast.as_ref().map(|t| t.text.clone()).unwrap_or_default();
    assert_eq!(t, "No menu here · Ctrl+Shift+P lists actions");
    assert!(cells(&t) <= max);
}

#[test]
fn intercept_actions_are_in_the_palette_with_titles() {
    for (cmd, id) in [
        (InterceptCmd::ForwardAll, "proxy.forward_all"),
        (InterceptCmd::ToggleResponses, "proxy.intercept_responses"),
        (InterceptCmd::ShowIntercept, "proxy.show_intercept"),
        (InterceptCmd::ShowHistory, "proxy.show_history"),
    ] {
        let a = Action::Intercept(cmd);
        assert_eq!(a.id(), id);
        assert!(a.is_bindable());
        assert_eq!(Action::from_id(id), Some(a));
    }
    assert!(!Action::Intercept(InterceptCmd::ForwardItem(InterceptId(1))).is_bindable());
}

// ---- rendering ------------------------------------------------------------

fn state_with(p: Proxy, intercept: bool) -> AppState {
    let mut s = app();
    s.proxy.intercept = intercept;
    s.proxy.pending = p.intercept.queue().len();
    s.tools[ToolId::Proxy.index()] = Box::new(p);
    s
}

fn draw(state: &mut AppState, w: u16, h: u16) -> (String, HitMap) {
    let mut term = match Terminal::new(TestBackend::new(w, h)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    let mut hits = HitMap::new();
    for _ in 0..2 {
        if let Err(e) = term.draw(|f| hits = crate::ui::render(state, f)) {
            panic!("{e}");
        }
        state.drawn(&hits);
    }
    let buf = term.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    (out, hits)
}

fn find(hits: &HitMap, w: u16, h: u16, want: &HitTarget) -> Option<(u16, u16)> {
    (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .find(|(x, y)| hits.hit(*x, *y) == Some(want))
}

#[test]
fn snapshot_intercept_off_and_waiting() {
    let fake = Fake::default();
    let p = shown(&fake);
    let mut s = state_with(p, false);
    let (screen, _) = draw(&mut s, 80, 24);
    assert!(screen.contains("Intercept is off"), "{screen}");
    assert!(screen.contains("Ctrl+T turns it on"), "{screen}");
    insta::assert_snapshot!("intercept_off_80x24", screen);

    let fake = Fake::on();
    let p = shown(&fake);
    let mut s = state_with(p, true);
    let (screen, _) = draw(&mut s, 80, 24);
    assert!(
        screen.contains("Waiting for requests to 127.0.0.1:8080"),
        "{screen}"
    );
    insta::assert_snapshot!("intercept_waiting_80x24", screen);
}

/// E6: an app state showing one held `text/plain` response with `body`
/// (intercept on).
pub(crate) fn held_response_state(body: &str) -> AppState {
    let fake = Fake::on();
    let mut p = shown(&fake);
    let msg = HttpMessage::response(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    );
    let s = summary(1, InterceptKind::Response, &msg, "http://example.com/a");
    park(&mut p, &fake, s, msg);
    state_with(p, true)
}

fn one_pending() -> (Fake, Proxy) {
    let fake = Fake::on();
    let mut p = shown(&fake);
    let msg = HttpMessage::request(LOGIN.to_vec());
    let s = summary(1, InterceptKind::Request, &msg, "http://example.com/login");
    park(&mut p, &fake, s, msg);
    (fake, p)
}

#[test]
fn snapshot_one_pending_request() {
    for (w, h) in [(120, 40), (80, 24)] {
        let (_, p) = one_pending();
        let mut s = state_with(p, true);
        let (screen, hits) = draw(&mut s, w, h);
        assert!(screen.contains("Intercept · request 1 of 1"), "{screen}");
        assert!(screen.contains("POST /login HTTP/1.1"), "{screen}");
        assert!(screen.contains("^Space forward"), "{screen}");
        // The buttons fire on release and carry the item id.
        let fwd = HitTarget::ReleaseButton(Box::new(Action::Intercept(InterceptCmd::ForwardItem(
            InterceptId(1),
        ))));
        assert!(
            find(&hits, w, h, &fwd).is_some(),
            "Forward button at {w}x{h}"
        );
        let toggle =
            HitTarget::ReleaseButton(Box::new(Action::Intercept(InterceptCmd::SetEnabled(false))));
        assert!(find(&hits, w, h, &toggle).is_some(), "toggle at {w}x{h}");
        insta::assert_snapshot!(format!("intercept_request_{w}x{h}"), screen);
    }
}

/// B5 UX (`intercept.md` §14): a WebSocket item is labelled `ws:binary`
/// in both the Pending row (whose column widens to 9 cells, so the label
/// is not cut) and the info line; binary bytes show as `\xNN` escapes.
#[test]
fn snapshot_a_websocket_binary_item() {
    for (w, h) in [(80, 24), (60, 16)] {
        let fake = Fake::on();
        let mut p = shown(&fake);
        let msg = HttpMessage::new(MessageKind::Request, b"\x00\x01ping\xff".to_vec());
        let mut s = summary(
            1,
            InterceptKind::WsToServer,
            &msg,
            "wss://chat.example.com/socket",
        );
        s.method = "binary".to_owned();
        s.target = Target::new(Scheme::Https, "chat.example.com", 443);
        park(&mut p, &fake, s, msg);
        park_get(&mut p, &fake, 2, "/next");
        let mut st = state_with(p, true);
        let (screen, _) = draw(&mut st, w, h);
        assert!(screen.contains("→ ws:binary message to"), "{screen}");
        assert!(screen.contains("→ ws:binary "), "{screen}");
        assert!(screen.contains("\\x00\\x01ping\\xff"), "{screen}");
        // Regression: `wss://` over an `https` target is the same place,
        // so no `· to …` note (every WebSocket item showed one).
        assert!(!screen.contains(" · to "), "{screen}");
        insta::assert_snapshot!(format!("intercept_ws_binary_{w}x{h}"), screen);
    }
}

#[test]
fn snapshot_a_response_and_a_queue() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    let resp = HttpMessage::response(
        b"HTTP/1.1 302 Found\r\nLocation: /home\r\nContent-Length: 0\r\n\r\n".to_vec(),
    );
    let s = summary(
        2,
        InterceptKind::Response,
        &resp,
        "http://example.com/login",
    );
    park(&mut p, &fake, s, resp);
    park_get(&mut p, &fake, 3, "/static/app.js");
    act(&mut p, &fake, row_click(1, true));
    let mut st = state_with(p, true);
    let (screen, _) = draw(&mut st, 80, 24);
    assert!(screen.contains("Intercept · response 2 of 3"), "{screen}");
    assert!(screen.contains("← 302 for GET"), "{screen}");
    insta::assert_snapshot!("intercept_response_80x24", screen);
}

#[test]
fn snapshot_framing_warning() {
    let (fake, mut p) = one_pending();
    // `[proxy] intercept_update_content_length = false`: the edit goes as
    // typed, so the warning stands.
    p.intercept.set_auto_length(false);
    act(
        &mut p,
        &fake,
        Action::Key(KeyChord::new(
            Mods {
                ctrl: true,
                ..Mods::NONE
            },
            Key::End,
        )),
    );
    type_text(&mut p, &fake, "&y=1");
    let mut s = state_with(p, true);
    // The warning names the fix key before the consequence (C5). Under the
    // lens it is on the Held rule (QA-2749), whole at 120 columns.
    let (wide, _) = draw(&mut s, 120, 24);
    assert!(
        wide.contains("! Content-Length 12 ≠ body 16 · M-K fixes · connection will close"),
        "{wide}"
    );
    let (screen, _) = draw(&mut s, 80, 24);
    let rule = screen
        .lines()
        .find(|l| l.contains("· edited"))
        .unwrap_or_default();
    assert!(rule.contains("! Content-Length 12 ≠ body 16"), "{screen}");
    // QA-2750: the held request's way on stays on the status line.
    let last = screen.lines().last().unwrap_or_default();
    assert!(last.contains("^Space forward · ^D drop"), "{screen}");
    insta::assert_snapshot!("intercept_framing_warning_80x24", screen);
}

/// The palette toggle is the app's (it flips the engine and saves the
/// setting); Proxy only mirrors what the app hands it.
#[test]
fn the_length_toggle_is_the_apps_and_the_view_mirrors_it() {
    let (fake, mut p) = one_pending();
    let toggle = Action::Intercept(InterceptCmd::ToggleAutoLength);
    assert!(matches!(act(&mut p, &fake, toggle).0, Handled::No));
    assert!(p.intercept.auto_length());
    act(
        &mut p,
        &fake,
        Action::Intercept(InterceptCmd::SetAutoLength(false)),
    );
    assert!(!p.intercept.auto_length());
    assert_eq!(
        crate::app::intercept_length_app::toggled_text(false, true),
        "Content-Length on forward: off · this session"
    );
}

/// User request 2026-12-15: with the update on forward on (the default)
/// the Held rule says what forward will send, as a note, not a warning.
#[test]
fn snapshot_length_updated_on_forward() {
    let (fake, mut p) = one_pending();
    act(
        &mut p,
        &fake,
        Action::Key(KeyChord::new(
            Mods {
                ctrl: true,
                ..Mods::NONE
            },
            Key::End,
        )),
    );
    type_text(&mut p, &fake, "&y=1");
    let mut s = state_with(p, true);
    let (screen, _) = draw(&mut s, 80, 24);
    let rule = screen
        .lines()
        .find(|l| l.contains("· edited"))
        .unwrap_or_default();
    assert!(
        rule.contains("Content-Length 12 → 16 on forward"),
        "{screen}"
    );
    assert!(!screen.contains("connection will close"), "{screen}");
    insta::assert_snapshot!("intercept_length_on_forward_80x24", screen);
}

/// QA-2103 (shell.md L9): under the lens shell Held's focused editor shows
/// its status in the status line (`1:1`), never `Ln, Col` on the pane
/// rule; the framing warning is the status line's caveat, and an unfocused
/// message pane marks it with `!` on its rule.
#[test]
fn held_editor_status_is_in_the_status_line() {
    let lens = |mut s: AppState| {
        s.theme_inputs.shell = crate::shell::Shell::Lens;
        s.theme = s.theme.with_shell(crate::shell::Shell::Lens);
        s
    };
    let (_, p) = one_pending();
    let mut s = lens(state_with(p, true));
    s.apply(Action::Intercept(InterceptCmd::ShowIntercept));
    let (screen, _) = draw(&mut s, 120, 40);
    assert!(!screen.contains("Ln 1, Col 1"), "{screen}");
    let last = screen.lines().last().unwrap_or_default();
    assert!(last.contains("1:1"), "{last}");

    let (fake, mut p) = one_pending();
    act(
        &mut p,
        &fake,
        Action::Key(KeyChord::new(
            Mods {
                ctrl: true,
                ..Mods::NONE
            },
            Key::End,
        )),
    );
    type_text(&mut p, &fake, "&y=1");
    // Sent as typed, so the framing warning stands.
    p.intercept.set_auto_length(false);
    let mut s = lens(state_with(p, true));
    s.apply(Action::Intercept(InterceptCmd::ShowIntercept));
    let (screen, _) = draw(&mut s, 120, 40);
    let last = screen.lines().last().unwrap_or_default();
    // (Cut at 120 cells beside the longer forward chord.)
    assert!(last.contains("! Content-Len"), "{last}");
    assert!(
        !screen.lines().take(39).any(|l| l.contains("Ln ")),
        "{screen}"
    );
}

fn hint_actions(p: &Proxy) -> Vec<Action> {
    p.hints().iter().map(|h| h.action.clone()).collect()
}

#[test]
fn hints_follow_state() {
    use Action::{Confirm, ExpandSelection, Forward, SendToRecast, ToggleIntercept};
    let fake = Fake::on();
    let mut p = shown(&fake);
    // Nothing pending: no dead ^F / ^D, in either pane.
    assert_eq!(hint_actions(&p), [ToggleIntercept]);
    act(&mut p, &fake, Action::FocusNext);
    assert_eq!(hint_actions(&p), [ToggleIntercept]);
    act(&mut p, &fake, Action::FocusPrev);

    park_get(&mut p, &fake, 1, "/a");
    assert_eq!(
        hint_actions(&p),
        [Forward, Action::Drop, SendToRecast, ToggleIntercept]
    );
    // A selection leads with expand (editor spec §9 #8).
    act(
        &mut p,
        &fake,
        Action::Key(KeyChord::new(
            Mods {
                shift: true,
                ..Mods::NONE
            },
            Key::Right,
        )),
    );
    assert_eq!(hint_actions(&p).first(), Some(&ExpandSelection));
    // Pending pane.
    act(&mut p, &fake, Action::FocusNext);
    assert_eq!(
        hint_actions(&p),
        [Forward, Action::Drop, Confirm, ToggleIntercept]
    );
    // A response cannot go to Recast, so that hint is not offered.
    let resp = HttpMessage::response(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec());
    let s = summary(2, InterceptKind::Response, &resp, "http://example.com/a");
    park(&mut p, &fake, s, resp);
    act(&mut p, &fake, row_click(1, true));
    assert_eq!(hint_actions(&p), [Forward, Action::Drop, ToggleIntercept]);
}

#[test]
fn snapshot_60x16_shows_forward_in_the_status_bar() {
    let (_, p) = one_pending();
    let mut s = state_with(p, true);
    let (screen, hits) = draw(&mut s, 60, 16);
    let last = screen.lines().last().unwrap_or_default().to_owned();
    // Rule 5: the pane name went before the first tool hint did.
    // QA-2761 (U8): below 64 cells the held keys read `^Space fwd · ^D drop`
    // and outrank `^G go to` (3 cells short beside it; Go to stays in the
    // menus and help).
    assert!(last.contains("^Space fwd · ^D drop"), "{last}");
    assert!(!last.contains("^G go to"), "{last}");
    assert!(!last.contains("› Intercept"), "{last}");
    // Rule 4: two blank cells before the first hint.
    assert!(last.contains("1 pending  "), "{last}");
    // `N pending` is a click target for the intercept view (request 9).
    let go = HitTarget::Button(Box::new(Action::Intercept(InterceptCmd::ShowIntercept)));
    // (The sub-tab label runs the same action; look in the status row.)
    let Some(x) = (0..60).find(|x| hits.hit(*x, 15) == Some(&go)) else {
        panic!("no target for `1 pending`: {last}");
    };
    let rest: String = last.chars().skip(usize::from(x)).collect();
    assert!(rest.starts_with("1 pending"), "{rest}");
    let width = (x..60)
        .take_while(|x| hits.hit(*x, 15) == Some(&go))
        .count();
    assert_eq!(width, "1 pending".len());
    insta::assert_snapshot!("intercept_request_60x16", screen);

    // At 80 columns the pane name gives way to `^D drop` (shell spec
    // section 4, rule 5, A6 review); with room for both it stays.
    let (_, p) = one_pending();
    let mut s = state_with(p, true);
    let (screen, _) = draw(&mut s, 80, 24);
    let last = screen.lines().last().unwrap_or_default().to_owned();
    assert!(!last.contains("› Intercept"), "{last}");
    assert!(last.contains("^Space forward · ^D drop"), "{last}");
    // The lens left segment names the lens (`Held`), not `Proxy ›
    // Intercept`; with room the held request's keys still lead.
    let (screen, _) = draw(&mut s, 200, 24);
    let last = screen.lines().last().unwrap_or_default().to_owned();
    assert!(last.starts_with(" Held"), "{last}");
    assert!(
        last.contains("^Space forward") && last.contains("^D drop"),
        "{last}"
    );
}

#[test]
fn clicking_pending_in_the_status_bar_opens_the_queue() {
    let (_, p) = one_pending();
    let mut s = state_with(p, true);
    s.active = ToolId::Recast.tab();
    let (_, hits) = draw(&mut s, 100, 30);
    let go = HitTarget::Button(Box::new(Action::Intercept(InterceptCmd::ShowIntercept)));
    let Some((x, y)) = find(&hits, 100, 30, &go) else {
        panic!("no `1 pending` target");
    };
    // A real press there: the click tracker resolves it to the action.
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let mut clicks = crate::hit::ClickTracker::default();
    let press = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: y,
        modifiers: KeyModifiers::NONE,
    };
    let Some(action) = clicks.translate(&press, &hits) else {
        panic!("press resolved to nothing");
    };
    s.apply(action);
    assert_eq!(s.active, ToolId::Proxy.tab());
    assert_eq!(s.tools[ToolId::Proxy.index()].focused_title(), "Intercept");
}

#[test]
fn the_info_line_names_the_real_target_when_it_differs() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    let msg = get("/a");
    // Absolute-form inside a tunnel to 10.0.0.5:8443.
    let mut s = summary(1, InterceptKind::Request, &msg, "http://example.com/a");
    s.target = Target::new(Scheme::Https, "10.0.0.5", 8443);
    park(&mut p, &fake, s.clone(), msg.clone());
    assert_eq!(
        super::intercept::target_note(&s).as_deref(),
        Some("https://10.0.0.5:8443")
    );
    let mut st = state_with(p, true);
    let (screen, _) = draw(&mut st, 120, 30);
    assert!(
        screen.contains("→ GET http://example.com/a · to https://10.0.0.5:8443 · from"),
        "{screen}"
    );
    // Same place: no note (host case and default port do not count).
    let same = summary(2, InterceptKind::Request, &msg, "http://EXAMPLE.com:80/a");
    assert_eq!(super::intercept::target_note(&same), None);
}

#[test]
fn hostile_summaries_cannot_inject_escapes() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    let msg = get("/a");
    let mut s = summary(
        1,
        InterceptKind::Request,
        &msg,
        "http://example.com/\u{1b}[2J",
    );
    s.method = "G\u{1b}]0;x\u{7}ET".into();
    park(&mut p, &fake, s, msg);
    let mut st = state_with(p, true);
    let (screen, _) = draw(&mut st, 80, 24);
    assert!(!screen.contains('\u{1b}'), "{screen}");
    assert!(!screen.contains('\u{7}'));
}

// ---- profiling ------------------------------------------------------------

/// Message just under [`intercept::EDIT_LIMIT`] with a body of `kind`.
fn near_limit(kind: &str) -> HttpMessage {
    let want = intercept::EDIT_LIMIT - 200;
    let (ctype, body): (&str, Vec<u8>) = match kind {
        "json" => {
            let mut b = b"[".to_vec();
            let mut i = 0u64;
            while b.len() < want - 64 {
                b.extend_from_slice(
                    format!("{{\"id\":{i},\"name\":\"user{i}\",\"ok\":true}},").as_bytes(),
                );
                i += 1;
            }
            b.extend_from_slice(b"{}]");
            ("application/json", b)
        }
        "lines" => {
            let mut b = Vec::new();
            let mut i = 0u64;
            while b.len() < want - 64 {
                b.extend_from_slice(format!("line {i} of a plain text body\n").as_bytes());
                i += 1;
            }
            ("text/plain", b)
        }
        _ => ("text/plain", vec![b'a'; want]),
    };
    let mut raw = format!(
        "POST /upload HTTP/1.1\r\nHost: example.com\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(&body);
    HttpMessage::request(raw)
}

/// Review follow-up: how long selecting a ~1 MiB item takes on the UI
/// thread (`cargo test --release -- --ignored --nocapture profile_`).
#[test]
#[ignore = "profiling; run in release"]
fn profile_selecting_a_1_mib_item() {
    // The first round pays one-time costs (thread start-up, lazy tables).
    for kind in ["json", "json", "lines", "one_line"] {
        let fake = Fake::on();
        let mut p = shown(&fake);
        let msg = near_limit(kind);
        let s = summary(1, InterceptKind::Request, &msg, "http://example.com/upload");
        let start = std::time::Instant::now();
        park(&mut p, &fake, s, msg);
        let load = start.elapsed();
        let mut st = state_with(p, true);
        let start = std::time::Instant::now();
        draw(&mut st, 200, 60);
        let frame = start.elapsed() / 2;
        println!("{kind}: load {load:?}, frame {frame:?}");
    }
    // Where a JSON load goes.
    let msg = near_limit("json");
    let t = std::time::Instant::now();
    let fresh = HttpMessage::request(msg.as_bytes().to_vec());
    let _ = fresh.body_detection();
    println!("json: detection {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let ed = crate::editor::Editor::new(msg.clone());
    println!("json: Editor::new {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let _ = ed.with_options(crate::editor::EditorOptions {
        line_numbers: true,
        wrap: true,
        show_status: false,
        ..crate::editor::EditorOptions::default()
    });
    println!("json: with_options {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let _ = super::intercept::framing_warning(&msg, "POST");
    println!("json: framing {:?}", t.elapsed());
}

// ---- QA review (B3) -------------------------------------------------------

/// A request whose body takes it past [`intercept::EDIT_LIMIT`].
fn huge_post() -> HttpMessage {
    let body = vec![b'a'; intercept::EDIT_LIMIT + 4096];
    let mut raw = format!(
        "POST /upload HTTP/1.1\r\nHost: example.com\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(&body);
    HttpMessage::request(raw)
}

#[test]
fn a_message_too_large_to_edit_is_only_ever_forwarded_unmodified() {
    // Forwarding the cut view would corrupt traffic: every path that sends
    // must pass `None` (the engine's own, complete bytes).
    let fake = Fake::on();
    let mut p = shown(&fake);
    let msg = huge_post();
    let s = summary(1, InterceptKind::Request, &msg, "http://example.com/upload");
    park(&mut p, &fake, s, msg.clone());
    let l = p
        .intercept
        .current_loaded()
        .map(|l| (l.too_large, l.editor.message().len()));
    assert_eq!(l, Some((true, super::VIEW_LIMIT)), "shown cut");

    // Every way of editing is refused.
    for a in [
        Action::Paste("injected".into()),
        Action::SelectAll,
        Action::Key(KeyChord::new(Mods::NONE, Key::Char('x'))),
        Action::Key(KeyChord::new(Mods::NONE, Key::Backspace)),
        Action::Key(KeyChord::new(Mods::NONE, Key::Delete)),
        Action::Key(KeyChord::new(Mods::NONE, Key::Enter)),
        Action::Undo,
        Action::Redo,
    ] {
        act(&mut p, &fake, a);
    }
    assert!(!p.intercept.is_edited(InterceptId(1)));
    let loaded = p.intercept.current_loaded();
    assert_eq!(
        loaded.map(|l| l.editor.message().len()),
        Some(super::VIEW_LIMIT)
    );
    // What would be sent (Recast, curl) is the whole message.
    assert_eq!(loaded.map(|l| l.current().as_bytes()), Some(msg.as_bytes()));
    assert_eq!(loaded.and_then(|l| l.warning.clone()), None);

    let (_, reqs) = act(&mut p, &fake, Action::SendToRecast);
    match reqs.as_slice() {
        [AppRequest::SendToRecast { request, .. }] => {
            assert_eq!(request.as_bytes(), msg.as_bytes(), "never the cut view");
        }
        other => panic!("{other:?}"),
    }

    act(&mut p, &fake, Action::Forward);
    assert_eq!(fake.take(), [Call::Forward(InterceptId(1), None)]);

    // Forward all and intercept-off never send it with "edits" either.
    for id in [2, 3] {
        let s = summary(
            id,
            InterceptKind::Request,
            &msg,
            "http://example.com/upload",
        );
        park(&mut p, &fake, s, msg.clone());
    }
    act(&mut p, &fake, Action::Paste("x".into()));
    act(&mut p, &fake, Action::Intercept(InterceptCmd::ForwardAll));
    assert_eq!(
        fake.take(),
        [
            Call::Forward(InterceptId(2), None),
            Call::Forward(InterceptId(3), None)
        ]
    );
    let s = summary(4, InterceptKind::Request, &msg, "http://example.com/upload");
    park(&mut p, &fake, s, msg.clone());
    act(&mut p, &fake, Action::Paste("x".into()));
    act(&mut p, &fake, Action::ToggleIntercept);
    assert_eq!(fake.take(), [Call::Toggle(false)], "released by the engine");
}

#[test]
fn a_button_released_after_the_queue_moved_fires_nothing() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let ev = |kind, (column, row): (u16, u16)| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let fwd = |id| {
        HitTarget::ReleaseButton(Box::new(Action::Intercept(InterceptCmd::ForwardItem(
            InterceptId(id),
        ))))
    };
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    let mut s = state_with(p, true);
    let (_, hits) = draw(&mut s, 80, 24);
    let Some(at) = find(&hits, 80, 24, &fwd(1)) else {
        panic!("no Forward button for item 1");
    };
    let mut clicks = crate::hit::ClickTracker::default();
    let down = clicks.translate(&ev(MouseEventKind::Down(MouseButton::Left), at), &hits);
    assert!(matches!(down, Some(Action::Click(_))), "{down:?}");

    // Item 1 leaves (client gone) while the button is held; the next frame
    // draws Forward for item 2 in the same place.
    s.handle_notice(EngineNotice::InterceptResolved {
        id: InterceptId(1),
        action: InterceptAction::ClientGone,
        pending: 1,
    });
    let (_, hits) = draw(&mut s, 80, 24);
    assert_eq!(hits.hit(at.0, at.1), Some(&fwd(2)), "moved on to item 2");
    let up = clicks.translate(&ev(MouseEventKind::Up(MouseButton::Left), at), &hits);
    assert_eq!(
        up, None,
        "a release over another item's button fires nothing"
    );
    assert!(fake.take().is_empty());
}

#[test]
fn forward_all_resolves_every_item_exactly_once_while_the_engine_races() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    for (id, path) in [(1, "/a"), (2, "/b"), (3, "/c"), (4, "/d")] {
        park_get(&mut p, &fake, id, path);
    }
    // Edit 1 and 2.
    type_text(&mut p, &fake, "X");
    act(&mut p, &fake, row_click(1, true));
    type_text(&mut p, &fake, "Y");
    // The engine times item 2 out and item 4's client goes away; neither
    // notice has arrived yet.
    fake.remove(InterceptId(2));
    fake.remove(InterceptId(4));
    let (_, reqs) = act(&mut p, &fake, Action::Intercept(InterceptCmd::ForwardAll));
    let calls = fake.take();
    assert!(
        matches!(
            calls.as_slice(),
            [Call::Forward(InterceptId(1), Some(b)), Call::Forward(InterceptId(3), None)]
                if b.starts_with(b"XGET /a")
        ),
        "{calls:?}"
    );
    assert_eq!(toasts(&reqs), ["Forwarded 2 messages"]);
    // The late notices find nothing left to resolve: no second forward, no
    // resurrected rows. The edited item that timed out still says its
    // edits were lost (a short-lived record outlives the mirror row).
    let mut c = cx();
    for (id, action) in [
        (1, InterceptAction::ForwardedEdited),
        (2, InterceptAction::TimedOut),
        (3, InterceptAction::Forwarded),
        (4, InterceptAction::ClientGone),
    ] {
        p.intercept.on_notice(
            &EngineNotice::InterceptResolved {
                id: InterceptId(id),
                action,
                pending: 0,
            },
            Some(&fake),
            &mut c,
        );
    }
    assert_eq!(
        toasts(&c.take_requests()),
        ["Edits discarded · timed out, sent unmodified"]
    );
    assert!(fake.take().is_empty());
    assert!(p.intercept.queue().is_empty());
    assert_eq!(p.intercept.loaded_count(), 0);
}

#[test]
fn intercept_off_with_an_edited_item_already_gone_sends_the_rest() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    type_text(&mut p, &fake, "X");
    act(&mut p, &fake, row_click(1, true));
    type_text(&mut p, &fake, "Y");
    fake.remove(InterceptId(1));
    let (_, reqs) = act(&mut p, &fake, Action::ToggleIntercept);
    let calls = fake.take();
    assert!(
        matches!(calls.as_slice(), [Call::Forward(InterceptId(2), Some(b)), Call::Toggle(false)] if b.starts_with(b"YGET /b")),
        "{calls:?}"
    );
    assert_eq!(
        toasts(&reqs),
        ["Intercept off · 1 held forwarded, 1 edited · {lens.traffic} shows it"]
    );
    // Item 1's notice comes after the mirror was cleared: the lost edits
    // are still named.
    let resolved = |id| EngineNotice::InterceptResolved {
        id: InterceptId(id),
        action: InterceptAction::ClientGone,
        pending: 0,
    };
    let mut c = cx();
    p.intercept.on_notice(&resolved(1), Some(&fake), &mut c);
    assert_eq!(
        toasts(&c.take_requests()),
        ["Edits discarded · the client disconnected"]
    );
    // Once only.
    p.intercept.on_notice(&resolved(1), Some(&fake), &mut c);
    assert!(c.take_requests().is_empty());
}

#[test]
fn the_record_of_departed_edits_is_short_lived() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    type_text(&mut p, &fake, "X");
    fake.remove(InterceptId(1));
    act(&mut p, &fake, Action::Intercept(InterceptCmd::ForwardAll));
    // The notice arrives much later (a minute): too late to matter.
    let later = std::time::Instant::now() + Duration::from_secs(60);
    let mut c = ToolCx::at(None, later);
    p.intercept.on_notice(
        &EngineNotice::InterceptResolved {
            id: InterceptId(1),
            action: InterceptAction::ClientGone,
            pending: 0,
        },
        Some(&fake),
        &mut c,
    );
    assert!(c.take_requests().is_empty());
}

#[test]
fn an_emptied_edit_released_by_forward_all_says_it_went_unmodified() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    act(&mut p, &fake, Action::SelectAll);
    press(&mut p, &fake, Key::Delete);
    assert_eq!(
        p.intercept
            .current_loaded()
            .map(|l| l.editor.message().len()),
        Some(0)
    );
    // A single forward refuses and keeps it.
    let (_, reqs) = act(&mut p, &fake, Action::Forward);
    assert_eq!(toasts(&reqs), ["The message is empty · nothing was sent"]);
    assert_eq!(p.intercept.queue().len(), 1);
    // Forward all lets the engine release it as parked, and says so.
    let (_, reqs) = act(&mut p, &fake, Action::Intercept(InterceptCmd::ForwardAll));
    assert_eq!(fake.take(), [Call::Forward(InterceptId(1), None)]);
    assert_eq!(toasts(&reqs), ["An emptied message was sent unmodified"]);
}

#[test]
fn a_resync_while_editing_keeps_the_current_edit() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    act(&mut p, &fake, row_click(1, true));
    type_text(&mut p, &fake, "Y");
    // Item 1 went and item 3 arrived while notices were dropped.
    fake.remove(InterceptId(1));
    let msg = get("/c");
    let s3 = summary(3, InterceptKind::Request, &msg, "http://example.com/c");
    fake.queue.borrow_mut().push((s3, msg));
    let mut c = cx();
    p.intercept.on_notice(
        &EngineNotice::Resync(Snapshot {
            pending: 2,
            intercept: true,
            ..Snapshot::default()
        }),
        Some(&fake),
        &mut c,
    );
    assert!(toasts(&c.take_requests()).is_empty(), "item 1 was unedited");
    assert_eq!(p.intercept.current(), Some(InterceptId(2)));
    assert!(p.intercept.is_edited(InterceptId(2)));
    type_text(&mut p, &fake, "Z");
    act(&mut p, &fake, Action::Forward);
    let calls = fake.take();
    assert!(
        matches!(calls.as_slice(), [Call::Forward(InterceptId(2), Some(b))] if b.starts_with(b"YZGET /b")),
        "{calls:?}"
    );
}

#[test]
fn paging_through_the_queue_keeps_editors_only_for_current_and_edited() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    for id in 1..=40 {
        park_get(&mut p, &fake, id, &format!("/{id}"));
    }
    type_text(&mut p, &fake, "X");
    act(&mut p, &fake, Action::FocusNext);
    for _ in 0..39 {
        act(&mut p, &fake, Action::ScrollDown);
        let n = p.intercept.loaded_count();
        assert!(n <= 2, "{n} editors");
    }
    assert_eq!(p.intercept.current(), Some(InterceptId(40)));
    assert!(p.intercept.is_edited(InterceptId(1)), "edits survive");
    // Back to an unedited item: it reloads.
    act(&mut p, &fake, row_click(19, false));
    assert!(p.intercept.current_loaded().is_some());
    // Resolved items free theirs.
    act(&mut p, &fake, row_click(0, false));
    act(&mut p, &fake, Action::Forward);
    assert_eq!(p.intercept.loaded_count(), 1, "only the new current");
}

#[test]
fn unedited_messages_never_get_a_framing_warning() {
    let warning = |s: InterceptSummary, msg: HttpMessage| {
        let fake = Fake::on();
        let mut p = shown(&fake);
        park(&mut p, &fake, s, msg);
        p.intercept.current_loaded().and_then(|l| l.warning.clone())
    };
    let req = |raw: &[u8]| HttpMessage::request(raw.to_vec());
    let resp = |raw: &[u8]| HttpMessage::response(raw.to_vec());
    let cases: Vec<(&str, InterceptKind, HttpMessage, &str)> = vec![
        // HTTP/2 request with a body and no Content-Length (DATA frames).
        (
            "h2 POST",
            InterceptKind::Request,
            req(b"POST /api HTTP/2\r\nHost: example.com\r\n\r\n{\"a\":1}"),
            "POST",
        ),
        (
            "chunked request",
            InterceptKind::Request,
            req(b"POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n"),
            "POST",
        ),
        // Upstream responses may use lenient chunk lines (bare LF).
        (
            "lenient chunked response",
            InterceptKind::Response,
            resp(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\nabc\n0\n\n"),
            "GET",
        ),
        (
            "HEAD response",
            InterceptKind::Response,
            resp(b"HTTP/1.1 200 OK\r\nContent-Length: 1234\r\n\r\n"),
            "HEAD",
        ),
        (
            "204",
            InterceptKind::Response,
            resp(b"HTTP/1.1 204 No Content\r\n\r\n"),
            "GET",
        ),
        (
            "304 with Content-Length",
            InterceptKind::Response,
            resp(b"HTTP/1.1 304 Not Modified\r\nContent-Length: 99\r\n\r\n"),
            "GET",
        ),
        (
            "h2 response",
            InterceptKind::Response,
            resp(b"HTTP/2 200\r\ncontent-type: text/plain\r\n\r\nhello"),
            "GET",
        ),
    ];
    for (name, kind, msg, method) in cases {
        let mut s = summary(1, kind, &msg, "http://example.com/");
        s.method = method.to_owned();
        assert_eq!(warning(s, msg), None, "{name}");
    }
}

#[test]
fn framing_warnings_for_edited_responses_and_http2() {
    // 204 answers carry no body: one typed in is named.
    let r204 = HttpMessage::response(b"HTTP/1.1 204 No Content\r\n\r\nx".to_vec());
    assert_eq!(
        framing_warning(&r204, "GET").as_deref(),
        Some("Body of 1 B where none is allowed · connection will close")
    );
    let chunked = HttpMessage::response(
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabcdef\r\n0\r\n\r\n".to_vec(),
    );
    assert_eq!(
        framing_warning(&chunked, "GET").as_deref(),
        Some("Chunked body is malformed · connection will close")
    );
    // HTTP/2 frames bodies itself: nothing to warn about.
    let h2 = HttpMessage::request(b"POST / HTTP/2\r\ncontent-length: 1\r\n\r\nabc".to_vec());
    assert_eq!(framing_warning(&h2, "POST"), None);

    // In the view: typing into a 204 raises it, undoing clears it.
    let fake = Fake::on();
    let mut p = shown(&fake);
    let msg = HttpMessage::response(b"HTTP/1.1 204 No Content\r\n\r\n".to_vec());
    let s = summary(1, InterceptKind::Response, &msg, "http://example.com/");
    park(&mut p, &fake, s, msg);
    let warn = |p: &Proxy| p.intercept.current_loaded().and_then(|l| l.warning.clone());
    assert_eq!(warn(&p), None);
    act(
        &mut p,
        &fake,
        Action::Key(KeyChord::new(
            Mods {
                ctrl: true,
                ..Mods::NONE
            },
            Key::End,
        )),
    );
    type_text(&mut p, &fake, "x");
    assert!(
        warn(&p).is_some_and(|w| w.starts_with("Body of 1 B where none")),
        "{:?}",
        warn(&p)
    );
    act(&mut p, &fake, Action::Undo);
    assert_eq!(warn(&p), None, "undone back to the original");
}

#[test]
fn hostile_hosts_are_escaped_in_toasts() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    let msg = get("/a");
    let mut s = summary(1, InterceptKind::Request, &msg, "http://example.com/a");
    s.host = "evil\u{1b}[2J\u{202e}.example".into();
    park(&mut p, &fake, s, msg);
    let (_, reqs) = act(&mut p, &fake, Action::Forward);
    let t = toasts(&reqs);
    assert_eq!(t.len(), 1);
    assert!(
        !t[0].contains('\u{1b}') && !t[0].contains('\u{202e}'),
        "{t:?}"
    );
}

/// A runtime whose only blocking thread is held until `gate` drops, so the
/// editor's background highlight stays queued (no timing races). `gate` is
/// declared first so it drops first, also on panic: the runtime's drop
/// waits for blocking tasks.
struct Gated {
    gate: std::sync::mpsc::Sender<()>,
    rt: tokio::runtime::Runtime,
}

fn gated_runtime() -> Gated {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .max_blocking_threads(1)
        .build()
        .expect("runtime");
    let (gate_tx, gate_rx) = std::sync::mpsc::channel::<()>();
    let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
    rt.spawn_blocking(move || {
        let _ = held_tx.send(());
        let _ = gate_rx.recv();
    });
    held_rx.recv().expect("gate held");
    Gated { gate: gate_tx, rt }
}

#[test]
fn a_large_intercepted_body_is_highlighted_without_a_keystroke() {
    // QA C3 re-review: opening a > 256 KiB body (editable up to 1 MiB)
    // starts a background highlight; the view used to arm its timer only on
    // edits, so the body stayed region-only until the user typed.
    let gated = gated_runtime();
    let _g = gated.rt.enter();
    let fake = Fake::on();
    let mut p = shown(&fake);
    let mut raw =
        b"POST /bulk HTTP/1.1\r\nHost: example.com\r\nContent-Type: application/json\r\n\r\n["
            .to_vec();
    while raw.len() < 300 * 1024 {
        raw.extend_from_slice(b"{\"k\":1},");
    }
    raw.extend_from_slice(b"1]");
    let msg = HttpMessage::request(raw);
    let s = summary(1, InterceptKind::Request, &msg, "http://example.com/bulk");
    park(&mut p, &fake, s, msg);
    let pending = |p: &Proxy| {
        p.intercept
            .current_loaded()
            .is_some_and(|l| l.editor.highlight_pending())
    };
    assert!(pending(&p), "large body opens region-only");
    let due = p.intercept.deadline().expect("timer armed on open");
    drop(gated.gate);
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let mut now = due;
    while pending(&p) {
        assert!(std::time::Instant::now() < deadline, "never highlighted");
        std::thread::sleep(Duration::from_millis(5));
        now = now.max(p.intercept.deadline().unwrap_or(now));
        p.intercept.on_tick(now);
    }
    assert_eq!(p.intercept.deadline(), None);
}

// ---- context menu (E3) ------------------------------------------------------

#[test]
fn the_intercept_menu_leads_with_forward_and_drop() {
    use crate::menu::{MenuTarget, NO_SELECTION};
    let fake = Fake::on();
    let mut p = shown(&fake);
    let menu = |p: &Proxy| {
        p.context_menu(&MenuTarget::Keyboard)
            .unwrap_or_else(|| panic!("intercept menu"))
    };
    let disabled = |m: &crate::menu::Menu, a: &Action| m.item(a).and_then(|i| i.disabled);
    let m = menu(&p);
    crate::menu::tests::assert_in_palette(&m);
    let forward_all = Action::Intercept(InterceptCmd::ForwardAll);
    for a in [Action::Forward, Action::Drop, forward_all.clone()] {
        assert_eq!(disabled(&m, &a), Some("nothing intercepted"), "{a:?}");
    }
    park_get(&mut p, &fake, 1, "/a");
    let m = menu(&p);
    assert_eq!(
        m.actions().first().cloned(),
        Some(Action::Forward),
        "Forward first"
    );
    for a in [
        Action::Forward,
        Action::Drop,
        forward_all,
        Action::SendToRecast,
    ] {
        assert_eq!(disabled(&m, &a), None, "{a:?}");
    }
    // The longest menu still fits an 80x24 screen without scrolling.
    assert!(m.entries().len() + 2 <= 24, "{} rows", m.entries().len());
    // The message editor's items follow (editable: Paste is on).
    assert_eq!(disabled(&m, &Action::PasteClipboard), None);
    assert_eq!(disabled(&m, &Action::Cut), Some(NO_SELECTION));
    // Running Forward (what the menu row runs) forwards the item.
    act(&mut p, &fake, Action::Forward);
    assert!(p.intercept.queue().is_empty());
}

#[test]
fn the_intercept_menu_offers_fix_content_length_only_when_it_helps() {
    use crate::menu::MenuTarget;
    let (fake, mut p) = one_pending();
    let menu = |p: &Proxy| {
        p.context_menu(&MenuTarget::Keyboard)
            .unwrap_or_else(|| panic!("intercept menu"))
    };
    // Unedited, length right: not listed.
    assert!(menu(&p).item(&Action::FixContentLength).is_none());
    act(
        &mut p,
        &fake,
        Action::Key(KeyChord::new(
            Mods {
                ctrl: true,
                ..Mods::NONE
            },
            Key::End,
        )),
    );
    type_text(&mut p, &fake, "yz");
    for pane in [MESSAGE, QUEUE] {
        p.intercept.panes_mut().set_focus(pane);
        let m = menu(&p);
        crate::menu::tests::assert_in_palette(&m);
        // Right after Forward / Drop / Forward all, enabled.
        let actions = m.actions();
        assert_eq!(
            actions.get(3),
            Some(&Action::FixContentLength),
            "{actions:?}"
        );
        assert_eq!(
            m.item(&Action::FixContentLength).and_then(|i| i.disabled),
            None
        );
        // One row more than the 24-row fit of the plain menu: with the
        // message pane focused it scrolls by that row (`▾ 1 more`).
        assert!(m.entries().len() + 2 <= 25, "{} rows", m.entries().len());
    }
    // Running it (what the row runs) cures the warning; the row goes.
    act(&mut p, &fake, Action::FixContentLength);
    assert!(menu(&p).item(&Action::FixContentLength).is_none());
}

#[test]
fn an_intercepted_response_cannot_be_sent_as_a_request() {
    use crate::menu::MenuTarget;
    let fake = Fake::on();
    let mut p = shown(&fake);
    let resp = HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec());
    let s = summary(7, InterceptKind::Response, &resp, "http://example.com/r");
    park(&mut p, &fake, s, resp);
    for pane in [MESSAGE, QUEUE] {
        p.intercept.panes_mut().set_focus(pane);
        let m = p
            .context_menu(&MenuTarget::Keyboard)
            .unwrap_or_else(|| panic!("menu"));
        crate::menu::tests::assert_in_palette(&m);
        for a in [
            Action::SendToRecast,
            Action::SendToRitual,
            Action::CopyAsCurl,
            Action::CopyAsHttp,
        ] {
            assert_eq!(m.item(&a).and_then(|i| i.disabled), Some("a response"));
        }
        assert_eq!(m.item(&Action::CopyUrl).and_then(|i| i.disabled), None);
        assert_eq!(
            m.item(&Action::Cut).is_some(),
            pane == MESSAGE,
            "editor items only in the message pane"
        );
        // H3 UX #5: Send to Scry is a queue-row item only (the
        // message menu must fit 24 rows), and a response may go.
        assert_eq!(
            m.item(&Action::SendToScry).map(|i| i.disabled),
            (pane == QUEUE).then_some(None),
        );
        assert!(m.entries().len() + 2 <= 24, "{} rows", m.entries().len());
    }
}

/// H3 UX #5: from the queue, Send to Scry takes the current message
/// as edited; in the message pane the app takes the editor instead.
#[test]
fn send_to_scry_from_the_queue_takes_the_edited_message() {
    use crate::tools::{ComparePart, Sources};
    let fake = Fake::on();
    let mut p = shown(&fake);
    p.intercept.panes_mut().set_focus(QUEUE);
    assert_eq!(p.compare_source(ComparePart::Request), None, "empty");
    park_get(&mut p, &fake, 1, "/a");
    p.intercept.panes_mut().set_focus(MESSAGE);
    assert_eq!(p.compare_source(ComparePart::Request), None);
    type_text(&mut p, &fake, "X");
    p.intercept.panes_mut().set_focus(QUEUE);
    let src = p
        .compare_source(ComparePart::Request)
        .unwrap_or_else(|| panic!("source"));
    assert_eq!(src.label, "Intercept · request");
    assert_eq!(
        &src.bytes,
        p.intercept.current_loaded().map(|l| l.current()).unwrap()
    );
    assert_ne!(src.bytes, get("/a"), "as edited");
    assert_eq!(p.compare_source(ComparePart::Response), None);
}

/// Findings review request 6: the Intercept editor menu (which gained the
/// Create finding rows) is clamped at 80x24 and says what is cut off
/// (`▾ n more`); a click on the cue scrolls a page.
#[test]
fn snapshot_intercept_editor_menu_overflow_80x24() {
    let (_, p) = one_pending();
    let s = state_with(p, true);
    let mut app = crate::testkit::App::with_state(s, 80, 24);
    app.settle();
    let (x, y) = app.find_text("Host:");
    app.right_click(x + 1, y);
    let screen = app.screen();
    assert!(screen.contains("Forward"), "{screen}");
    assert!(screen.contains("▾ "), "overflow cue: {screen}");
    // QA-137: the status bar stays readable under the menu, and the row
    // above the cue is an item, never a blank or a rule.
    let lines: Vec<&str> = screen.lines().collect();
    let last = lines.last().copied().unwrap_or_default();
    assert!(last.contains("Esc close"), "status bar covered: {last}");
    assert!(!last.contains('┛'), "{last}");
    let cue_row = lines
        .iter()
        .position(|l| l.contains("▾ "))
        .unwrap_or_else(|| panic!("{screen}"));
    let above = lines
        .get(cue_row.saturating_sub(1))
        .copied()
        .unwrap_or_default();
    let inner: String = above
        .chars()
        .skip_while(|c| *c != '┃')
        .skip(1)
        .take_while(|c| *c != '┃')
        .collect();
    assert!(
        !inner.trim().is_empty() && !inner.contains('─'),
        "row above the cue: {above:?}"
    );
    insta::assert_snapshot!("menu_intercept_editor_80x24", screen);
    let cue =
        |t: &HitTarget| matches!(t, HitTarget::Button(a) if matches!(**a, Action::MenuPage { .. }));
    let (cx_, cy) = app.find(cue);
    app.click(cx_, cy);
    let screen = app.screen();
    assert!(screen.contains("▴ "), "scrolled: {screen}");
}

/// MR: a held request the proxy's rules already changed says which rules
/// on its title (what the user edits is what is sent).
#[test]
fn a_held_request_names_the_rules_that_changed_it() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    let msg = HttpMessage::request(LOGIN.to_vec());
    let mut s = summary(1, InterceptKind::Request, &msg, "http://example.com/login");
    s.rewritten_by = vec!["no-gzip".to_owned()];
    park(&mut p, &fake, s, msg);
    let mut st = state_with(p, true);
    let (screen, _) = draw(&mut st, 120, 40);
    assert!(
        screen.contains("Intercept · request 1 of 1 · rule no-gzip applied"),
        "{screen}"
    );
}

// ---- the semantic tree (ST5 lane C) ----------------------------------------

/// Held on the semantic tree (`intercept_render.rs`, schema in
/// `docs/ux/intercept.md` "Tree schema"): the chain is the pane chain in
/// every state, every node action resolves, the snapshot, and the drawn
/// bar and rows are nodes in the layout map.
mod held_tree {
    use super::*;
    use crate::dispatch::View as TreeView;
    use hexe_core::tree::{NodeKey, NodeState};

    fn view_of(p: &Proxy) -> TreeView {
        TreeView::ported(p.tree())
    }

    /// Behaviour unchanged: in every state the tree's focus path gives the
    /// keymap chain the pane chain gave.
    #[test]
    fn the_chain_is_the_pane_chain_in_every_state() {
        let fake = Fake::on();
        let mut p = shown(&fake);
        let check = |p: &Proxy, what: &str| {
            assert_eq!(view_of(p).chain(), p.focus_chain(), "{what}");
        };
        for pane in [MESSAGE, QUEUE] {
            p.intercept.panes_mut().set_focus(pane);
            check(&p, &format!("empty, pane {pane}"));
        }
        park_get(&mut p, &fake, 1, "/a");
        park_get(&mut p, &fake, 2, "/b");
        for pane in [MESSAGE, QUEUE] {
            p.intercept.panes_mut().set_focus(pane);
            check(&p, &format!("two held, pane {pane}"));
        }
    }

    /// Every node action resolves; the focused Pending row is the current
    /// item; the bar's sending buttons are never offered to agents.
    #[test]
    fn every_node_action_resolves_and_nothing_is_an_agents() {
        let fake = Fake::on();
        let mut p = shown(&fake);
        park_get(&mut p, &fake, 1, "/a");
        park_get(&mut p, &fake, 2, "/b");
        p.intercept.panes_mut().set_focus(QUEUE);
        let v = view_of(&p);
        let tree = v.tree();
        assert_eq!(tree.problems(), [], "build problems");
        let mut n = 0;
        for node in tree.preorder() {
            for a in &node.actions {
                assert!(
                    v.resolve(node.id, a.name.as_str()).is_some(),
                    "{:?}",
                    a.name
                );
                // The message role's bottom bar: find is `read`.
                if crate::ui::roles::message::find::agent_readable(a.name.as_str()) {
                    continue;
                }
                assert_eq!(a.agent, hexe_core::tree::AgentExposure::Never);
                // (The bar's replace and options: counted by its own tests.)
                if a.name.as_str().starts_with("find.") {
                    continue;
                }
                n += 1;
            }
        }
        assert_eq!(n, 5, "the bar's five buttons");
        let focus = v.focus();
        let last = focus.last().map(|n| n.key.clone());
        assert_eq!(last, Some(NodeKey::Intercept(InterceptId(1))));
    }

    /// Nothing held: Forward and Drop are disabled, so their keys and
    /// presses offer nothing from the tree.
    #[test]
    fn nothing_held_disables_forward_and_drop() {
        let fake = Fake::on();
        let p = shown(&fake);
        let v = view_of(&p);
        for key in ["forward", "drop"] {
            let n = v
                .tree()
                .preorder()
                .find(|n| n.key == NodeKey::slot(key))
                .unwrap_or_else(|| panic!("{key}"));
            assert!(n.state.contains(NodeState::DISABLED), "{key}");
        }
    }

    /// The tree of two held requests, the head in the editor.
    #[test]
    fn tree_snapshot() {
        let fake = Fake::on();
        let mut p = shown(&fake);
        park_get(&mut p, &fake, 1, "/a");
        park_get(&mut p, &fake, 2, "/b?q=1");
        let v = view_of(&p);
        insta::assert_snapshot!("tree__held__two_held", crate::tree::snapshot(v.tree()));
    }

    /// The drawn frame places the bar's buttons, the message and each
    /// Pending row as nodes in the layout map.
    #[test]
    fn the_drawn_view_places_its_nodes() {
        let fake = Fake::on();
        let mut p = shown(&fake);
        park_get(&mut p, &fake, 1, "/a");
        park_get(&mut p, &fake, 2, "/b");
        let mut s = state_with(p, true);
        let (screen, hits) = draw(&mut s, 100, 30);
        let placed = hits.layout().len();
        assert!(placed >= 5 + 1 + 2, "{placed} placed\n{screen}");
        assert!(screen.contains("Pending · 2"), "{screen}");
    }

    /// Regression (real-app run): with the Pending list focused on its
    /// current row, its rule is the focused one (`━ ▸ Pending`).
    #[test]
    fn a_focused_pending_row_marks_the_pending_rule() {
        let fake = Fake::on();
        let mut p = shown(&fake);
        park_get(&mut p, &fake, 1, "/a");
        p.intercept.panes_mut().set_focus(QUEUE);
        let mut s = state_with(p, true);
        let (screen, _) = draw(&mut s, 100, 30);
        assert!(screen.contains("━ ▸ Pending · 1"), "{screen}");
    }
}
