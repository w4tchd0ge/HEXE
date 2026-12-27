//! Intercept view tests (B3): the queue model against a fake intercept
//! queue, the app's no-auto-switch rule, and rendering snapshots.

use std::cell::{Cell, RefCell};
use std::time::{Duration, UNIX_EPOCH};

use hexe_core::http::{HttpMessage, MessageKind};
use hexe_core::intercept::{
    forward_length_update, InterceptAction, InterceptError, InterceptId, InterceptKind,
    InterceptSummary, LengthUpdate, Pass, PassId, PassRule, RequestKind, SeenKind,
};
use hexe_core::net::{parse_authority, Scheme, Target};
use hexe_core::proxy::ExchangeId;
use ratatui::backend::TestBackend;
use ratatui::Terminal;

use super::actions::InterceptCmd;
use super::intercept::{
    framing_warning, target_of, InterceptApi, KeptWhy, CHANGED, MAX_KEPT, MESSAGE, QUEUE,
};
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
    /// Pass rules, with their numbers.
    rules: RefCell<Vec<Pass>>,
    next_rule: Cell<u64>,
    /// Kinds seen (the most recent first).
    seen: RefCell<Vec<SeenKind>>,
    /// Kinds nobody chose pass.
    new_pass: Cell<bool>,
    /// Requests whose response is to stop.
    stopped: RefCell<Vec<InterceptId>>,
    /// The request every held response answers.
    request: RefCell<Option<HttpMessage>>,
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
    fn forward_with(
        &self,
        id: InterceptId,
        edited: Option<HttpMessage>,
        stop_response: bool,
    ) -> Result<Option<LengthUpdate>, InterceptError> {
        let done = self.forward(id, edited);
        if done.is_ok() && stop_response {
            self.stopped.borrow_mut().push(id);
        }
        done
    }
    fn request_of(&self, id: InterceptId) -> Option<HttpMessage> {
        let q = self.queue.borrow();
        let (s, _) = q.iter().find(|(s, _)| s.id == id)?;
        (s.kind == InterceptKind::Response)
            .then(|| self.request.borrow().clone())
            .flatten()
    }
    fn add_pass(&self, rule: PassRule) -> Result<PassId, InterceptError> {
        let id = PassId(self.next_rule.replace(self.next_rule.get() + 1));
        for s in self.seen.borrow_mut().iter_mut() {
            s.stops &= !rule.matches(&s.kind);
        }
        self.rules.borrow_mut().push(Pass {
            id,
            rule,
            passed: 0,
        });
        Ok(id)
    }
    fn remove_pass(&self, id: PassId) -> bool {
        let mut rules = self.rules.borrow_mut();
        let before = rules.len();
        rules.retain(|p| p.id != id);
        rules.len() != before
    }
    fn passes(&self) -> Vec<Pass> {
        self.rules.borrow().clone()
    }
    fn seen_kinds(&self) -> Vec<SeenKind> {
        self.seen.borrow().clone()
    }
    fn stop_kind(&self, kind: RequestKind) {
        let rules = self.rules.borrow();
        for s in self.seen.borrow_mut().iter_mut() {
            if s.kind == kind && !rules.iter().any(|p| p.rule.matches(&kind)) {
                s.stops = true;
            }
        }
    }
    fn stops_new(&self) -> bool {
        !self.new_pass.get()
    }
    fn set_stops_new(&self, on: bool) {
        self.new_pass.set(!on);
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

/// A request to read `url`'s kind from (a response and a WebSocket message
/// have none of their own here).
fn kind_request(kind: InterceptKind, msg: &HttpMessage, url: &str) -> HttpMessage {
    if kind == InterceptKind::Request {
        return msg.clone();
    }
    let path = url
        .split_once("://")
        .and_then(|(_, rest)| rest.find('/').and_then(|i| rest.get(i..)))
        .unwrap_or("/");
    get(path)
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
        since: crate::tools::wall_now() - Duration::from_secs(90 / id.max(1)),
        request_kind: RequestKind::of(&url_target(url), &kind_request(kind, msg, url)),
        rewritten_by: Vec::new(),
    }
}

fn cx() -> ToolCx {
    ToolCx::default()
}

/// Parks `msg` in the fake and tells the view, as the engine would.
fn park(p: &mut Proxy, fake: &Fake, s: InterceptSummary, msg: HttpMessage) {
    park_in(p, fake, s, msg, &mut cx());
}

/// [`park`] at the time of `cx`.
fn park_in(p: &mut Proxy, fake: &Fake, s: InterceptSummary, msg: HttpMessage, cx: &mut ToolCx) {
    fake.queue.borrow_mut().push((s.clone(), msg));
    let pending = fake.queue.borrow().len();
    p.intercept.on_notice(
        &EngineNotice::InterceptQueued {
            summary: Box::new(s),
            pending,
        },
        Some(fake),
        cx,
    );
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

/// [`park_get`] at an explicit time.
fn park_get_at(p: &mut Proxy, fake: &Fake, id: u64, path: &str, now: std::time::Instant) {
    let msg = get(path);
    let url = format!("http://example.com{path}");
    let s = summary(id, InterceptKind::Request, &msg, &url);
    park_in(p, fake, s, msg, &mut ToolCx::at(None, now));
}

/// The notice that message `id` left because its client did.
fn resolved(id: u64) -> EngineNotice {
    EngineNotice::InterceptResolved {
        id: InterceptId(id),
        action: InterceptAction::ClientGone,
        pending: 0,
    }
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

/// Runs `action` as a user who takes their time: each call is five seconds
/// after the one before, so nothing is held back ([`act_at`] for the rest).
fn act(p: &mut Proxy, fake: &Fake, action: Action) -> (Handled, Vec<AppRequest>) {
    thread_local! {
        static CALLS: Cell<u64> = const { Cell::new(0) };
    }
    let n = CALLS.replace(CALLS.get() + 1) + 1;
    let now = std::time::Instant::now() + Duration::from_secs(5 * n);
    act_at(p, fake, action, now)
}

/// [`act`] at an explicit time.
fn act_at(
    p: &mut Proxy,
    fake: &Fake,
    action: Action,
    now: std::time::Instant,
) -> (Handled, Vec<AppRequest>) {
    let mut cx = ToolCx::at(None, now);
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

/// The button says how many it was drawn for: what arrived since stays.
#[test]
fn the_forward_all_button_leaves_what_arrived_since_it_was_drawn() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    for (id, path) in [(1, "/a"), (2, "/b"), (3, "/c")] {
        park_get(&mut p, &fake, id, path);
    }
    let cmd = InterceptCmd::ForwardAllUpto(InterceptId(2));
    act(&mut p, &fake, Action::Intercept(cmd));
    assert_eq!(
        fake.take(),
        [1, 2].map(|i| Call::Forward(InterceptId(i), None))
    );
    assert_eq!(p.intercept.current(), Some(InterceptId(3)));
}

// ---- kinds ------------------------------------------------------------------

/// Three polls, a cart request between them, one more poll.
fn polls(p: &mut Proxy, fake: &Fake) {
    for (id, path) in [
        (1, "/api/poll?t=1"),
        (2, "/api/cart"),
        (3, "/api/poll?t=3"),
        (4, "/api/poll?t=4"),
    ] {
        park_get(p, fake, id, path);
    }
}

#[test]
fn a_kind_is_forwarded_or_dropped_only_as_far_as_the_button_said() {
    for forward in [true, false] {
        let fake = Fake::on();
        let mut p = shown(&fake);
        polls(&mut p, &fake);
        let Some((group, upto)) = p.intercept.kind_now() else {
            panic!("no kind shown");
        };
        assert_eq!(upto, InterceptId(4));
        // One more of the kind after the button was drawn.
        park_get(&mut p, &fake, 5, "/api/poll?t=5");
        let cmd = if forward {
            InterceptCmd::ForwardKindUpto { group, upto }
        } else {
            InterceptCmd::DropKindUpto { group, upto }
        };
        let later = std::time::Instant::now() + Duration::from_secs(5);
        let (_, reqs) = act_at(&mut p, &fake, Action::Intercept(cmd), later);
        let want = [1, 3, 4].map(|i| match forward {
            true => Call::Forward(InterceptId(i), None),
            false => Call::Drop(InterceptId(i)),
        });
        assert_eq!(fake.take(), want);
        let left: Vec<u64> = p.intercept.queue().iter().map(|s| s.id.0).collect();
        assert_eq!(left, [2, 5]);
        let verb = if forward { "Forwarded" } else { "Dropped" };
        assert_eq!(toasts(&reqs), [format!("{verb} 3 · GET /api/poll")]);
    }
}

/// QA-3124 for a whole kind: a click already under way does not send the
/// kind that took the screen.
#[test]
fn a_kind_that_just_took_the_screen_ignores_a_click() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    polls(&mut p, &fake);
    let Some((group, upto)) = p.intercept.kind_now() else {
        panic!("no kind shown");
    };
    let cmd = Action::Intercept(InterceptCmd::ForwardKindUpto { group, upto });
    act_at(&mut p, &fake, cmd, std::time::Instant::now());
    assert!(fake.take().is_empty());
}

#[test]
fn a_kind_forwards_its_edits_and_leaves_a_kept_one() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    polls(&mut p, &fake);
    type_text(&mut p, &fake, "X");
    act(
        &mut p,
        &fake,
        Action::Intercept(InterceptCmd::SelectItem(InterceptId(3))),
    );
    p.intercept.panes_mut().set_focus(MESSAGE);
    type_text(&mut p, &fake, "Y");
    // The browser gives up on 3: its edit is kept, and nobody waits.
    fake.remove(InterceptId(3));
    let mut c = cx();
    p.intercept.on_notice(
        &EngineNotice::InterceptResolved {
            id: InterceptId(3),
            action: InterceptAction::ClientGone,
            pending: 3,
        },
        Some(&fake),
        &mut c,
    );
    act(&mut p, &fake, Action::Intercept(InterceptCmd::ForwardKind));
    let calls = fake.take();
    assert!(
        matches!(
            calls.as_slice(),
            [Call::Forward(InterceptId(1), Some(b)), Call::Forward(InterceptId(4), None)]
                if b.starts_with(b"XGET")
        ),
        "{calls:?}"
    );
    assert!(p.intercept.kept(InterceptId(3)).is_some());
}

#[test]
fn after_a_forward_the_next_of_the_same_kind_is_shown() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    polls(&mut p, &fake);
    for want in [3, 4, 2] {
        act(&mut p, &fake, Action::Forward);
        assert_eq!(p.intercept.current(), Some(InterceptId(want)));
    }
}

/// Letting a kind pass sends nothing, says so, and the same action takes
/// it back; a wider rule covers the narrow one.
#[test]
fn a_kind_passes_and_is_stopped_again() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    polls(&mut p, &fake);
    let pass = Action::Intercept(InterceptCmd::LetPass);
    let (_, reqs) = act(&mut p, &fake, pass.clone());
    assert_eq!(toasts(&reqs), ["Passes now · GET /api/poll"]);
    assert!(fake.take().is_empty(), "nothing is sent");
    assert_eq!(p.intercept.queue().len(), 4);
    assert_eq!(fake.passes().len(), 1);
    let (_, reqs) = act(&mut p, &fake, pass);
    assert_eq!(toasts(&reqs), ["Stops again · GET /api/poll"]);
    assert!(fake.passes().is_empty());
    // The menu's widths; each says how many of it wait.
    let Some((kind, widths)) = p.intercept.widths() else {
        panic!("no widths");
    };
    let counts: Vec<usize> = widths.iter().map(|(_, n)| *n).collect();
    assert_eq!(counts, [3, 4, 4, 4]);
    let wider = InterceptCmd::LetPassWidth { kind, width: 1 };
    act(&mut p, &fake, Action::Intercept(wider));
    let passing = p.intercept.passing();
    assert!(p
        .intercept
        .groups()
        .list()
        .iter()
        .all(|g| passing.rule_for(&g.kind).is_some()));
    // Its row on the page takes it back.
    let Some(id) = fake.passes().first().map(|r| r.id) else {
        panic!("no rule");
    };
    act(&mut p, &fake, Action::Intercept(InterceptCmd::TakeBack(id)));
    assert!(fake.passes().is_empty());
}

#[test]
fn a_ticked_request_has_its_response_stopped() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    let tick = Action::Intercept(InterceptCmd::StopResponse);
    act(&mut p, &fake, tick);
    assert!(p.intercept.stops_response(InterceptId(1)));
    act(&mut p, &fake, Action::Forward);
    assert_eq!(*fake.stopped.borrow(), [InterceptId(1)]);
    // The tick was for that one request.
    act(&mut p, &fake, Action::Forward);
    assert_eq!(*fake.stopped.borrow(), [InterceptId(1)]);
}

/// A held response shows the request it answers; only its own editor takes
/// typing.
#[test]
fn a_response_shows_its_request_read_only() {
    let fake = Fake::on();
    *fake.request.borrow_mut() = Some(get("/login"));
    let mut p = shown(&fake);
    let resp = HttpMessage::response(b"HTTP/1.1 302 Found\r\nContent-Length: 0\r\n\r\n".to_vec());
    let s = summary(
        1,
        InterceptKind::Response,
        &resp,
        "http://example.com/login",
    );
    park(&mut p, &fake, s, resp);
    p.intercept.panes_mut().set_focus(super::intercept::ANSWERS);
    type_text(&mut p, &fake, "X");
    act(&mut p, &fake, Action::Forward);
    assert_eq!(fake.take(), [Call::Forward(InterceptId(1), None)]);
}

#[test]
fn an_edit_shows_what_it_changed_and_is_undone_in_one_step() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    let change = |p: &Proxy| {
        p.intercept
            .current_loaded()
            .and_then(|l| l.change.as_ref().map(|c| (c.places, c.line)))
    };
    assert_eq!(change(&p), None);
    type_text(&mut p, &fake, "X");
    assert_eq!(change(&p), Some((Some(1), 1)));
    // The message before the edit is only read.
    act(&mut p, &fake, Action::Intercept(InterceptCmd::ShowBefore));
    type_text(&mut p, &fake, "Z");
    act(&mut p, &fake, Action::Intercept(InterceptCmd::ShowBefore));
    assert!(p.intercept.is_edited(InterceptId(1)));
    act(&mut p, &fake, Action::Intercept(InterceptCmd::UndoEdit));
    assert_eq!(change(&p), None);
    assert!(!p.intercept.is_edited(InterceptId(1)));
    act(&mut p, &fake, Action::Forward);
    assert_eq!(fake.take(), [Call::Forward(InterceptId(1), None)]);
}

// ---- nothing held: the chooser ----------------------------------------------

/// Two kinds seen, intercept off.
fn seen_two(fake: &Fake) -> Proxy {
    let target = Target::new(Scheme::Http, "example.com", 80);
    let seen = |path: &str, count| SeenKind {
        kind: RequestKind::of(&target, &get(path)),
        count,
        stops: true,
    };
    *fake.seen.borrow_mut() = vec![seen("/api/cart", 2), seen("/api/poll", 31)];
    shown(fake)
}

#[test]
fn the_chooser_ticks_what_stops() {
    let fake = Fake::default();
    let mut p = seen_two(&fake);
    let stops = |p: &Proxy| -> Vec<bool> {
        let seen = &p.intercept.passing().seen;
        seen.iter().map(|(_, k)| k.stops).collect()
    };
    assert_eq!(p.focus_chain(), [Context::List, Context::Proxy]);
    // The first seen is on top; Enter unticks the row under the marker.
    act(&mut p, &fake, Action::ScrollDown);
    act(&mut p, &fake, Action::Confirm);
    assert_eq!(stops(&p), [true, false]);
    act(&mut p, &fake, Action::Confirm);
    assert_eq!(stops(&p), [true, true]);
    assert!(fake.passes().is_empty());
}

/// Enter meant for a tick does not edit the message that arrived just then.
#[test]
fn a_message_landing_in_the_chooser_takes_no_keys_at_once() {
    let fake = Fake::on();
    let mut p = seen_two(&fake);
    act(&mut p, &fake, Action::ScrollDown);
    park_get(&mut p, &fake, 1, "/a");
    let now = std::time::Instant::now();
    act_at(&mut p, &fake, Action::Confirm, now);
    for a in typed("X") {
        act_at(&mut p, &fake, a, now);
    }
    assert!(!p.intercept.is_edited(InterceptId(1)));
    let later = now + Duration::from_secs(1);
    for a in typed("X") {
        act_at(&mut p, &fake, a, later);
    }
    assert!(p.intercept.is_edited(InterceptId(1)));
}

/// `Forward these 3` pressed, a fourth arrives, released: the three go.
#[test]
fn a_release_on_the_grown_kind_button_sends_what_was_pressed() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let button = |upto| {
        let upto = InterceptId(upto);
        let cmd = InterceptCmd::ForwardKindUpto { group: 1, upto };
        HitTarget::ReleaseButton(Box::new(Action::Intercept(cmd)))
    };
    let r = ratatui::layout::Rect::new(0, 0, 10, 1);
    let (mut before, mut after) = (HitMap::new(), HitMap::new());
    before.push(r, button(3));
    after.push(r, button(4));
    let ev = |kind| MouseEvent {
        kind,
        column: 2,
        row: 0,
        modifiers: KeyModifiers::NONE,
    };
    let mut clicks = crate::hit::ClickTracker::default();
    clicks.translate(&ev(MouseEventKind::Down(MouseButton::Left)), &before);
    let up = clicks.translate(&ev(MouseEventKind::Up(MouseButton::Left)), &after);
    let HitTarget::ReleaseButton(want) = button(3) else {
        panic!("a release button");
    };
    assert_eq!(up, Some(*want));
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
fn a_head_that_vanishes_advances_and_an_edit_is_kept_until_discarded() {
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
        ["Edit kept · the browser gave up waiting"]
    );
    assert_eq!(p.intercept.kept(InterceptId(1)), Some(KeptWhy::GaveUp));
    // Nobody waits for it: forwarding and dropping do nothing to it.
    for a in [Action::Forward, Action::Drop] {
        let (_, reqs) = act(&mut p, &fake, a);
        assert_eq!(
            toasts(&reqs),
            ["Nobody waits for it now · Recast can send it"]
        );
    }
    assert!(fake.take().is_empty());
    assert_eq!(p.intercept.current(), Some(InterceptId(1)));
    let (_, reqs) = act(&mut p, &fake, Action::Intercept(InterceptCmd::DiscardEdit));
    assert_eq!(toasts(&reqs), ["Edit discarded"]);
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

/// The first `Send to Recast` request among `reqs`.
fn to_recast(reqs: &[AppRequest]) -> Option<Vec<u8>> {
    reqs.iter().find_map(|r| match r {
        AppRequest::SendToRecast { request, .. } => Some(request.as_bytes().to_vec()),
        _ => None,
    })
}

/// QA-3125: the user was still typing when the browser stopped waiting. The
/// edit stays on screen and can go to Recast.
#[test]
fn an_edit_survives_the_browser_giving_up() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    type_text(&mut p, &fake, "X");
    fake.remove(InterceptId(1));
    p.intercept.on_notice(
        &EngineNotice::InterceptResolved {
            id: InterceptId(1),
            action: InterceptAction::ClientGone,
            pending: 1,
        },
        Some(&fake),
        &mut cx(),
    );
    assert_eq!(p.intercept.current(), Some(InterceptId(1)), "still shown");
    let (_, reqs) = act(&mut p, &fake, Action::SendToRecast);
    let sent = to_recast(&reqs).unwrap_or_default();
    assert!(sent.starts_with(b"XGET /a HTTP/1.1\r\n"), "{reqs:?}");
    assert!(fake.take().is_empty(), "nothing was sent anywhere");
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
        ["Edit kept · timed out, sent unmodified"]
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
        ["Edit kept · the message left the queue"]
    );
    let ids: Vec<u64> = p.intercept.queue().iter().map(|s| s.id.0).collect();
    assert_eq!(ids, [1, 2, 3]);
    assert_eq!(p.intercept.kept(InterceptId(1)), Some(KeptWhy::Unknown));
    assert_eq!(p.intercept.current(), Some(InterceptId(1)));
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
    let (_, reqs) = act_at(
        &mut p,
        &fake,
        Action::Intercept(InterceptCmd::ForwardItem(InterceptId(1))),
        std::time::Instant::now() + Duration::from_secs(5),
    );
    assert_eq!(toasts(&reqs), ["That message already left the queue"]);
    assert!(fake.take().is_empty(), "item 2 is untouched");
    assert_eq!(p.intercept.current(), Some(InterceptId(2)));
}

/// QA-3124: the button under the pointer is the next message's as soon as
/// the first one left, so the second half of a double click used to send a
/// message nobody has read.
#[test]
fn a_double_click_on_forward_or_drop_acts_on_one_message() {
    type Cmd = fn(InterceptId) -> InterceptCmd;
    type Want = fn(InterceptId) -> Call;
    let cases: [(Cmd, Want); 2] = [
        (InterceptCmd::ForwardItem, |id| Call::Forward(id, None)),
        (InterceptCmd::DropItem, Call::Drop),
    ];
    for (cmd, want) in cases {
        let fake = Fake::on();
        let mut p = shown(&fake);
        for (id, path) in [(1, "/a"), (2, "/b"), (3, "/c")] {
            park_get(&mut p, &fake, id, path);
        }
        // Well after the messages arrived: the first is on screen.
        let t0 = std::time::Instant::now() + Duration::from_secs(5);
        // Each press fires what the button under the pointer was drawn for.
        let click = |p: &mut Proxy, ms: u64| {
            let Some(id) = p.intercept.current() else {
                panic!("nothing shown");
            };
            let now = t0 + Duration::from_millis(ms);
            act_at(p, &fake, Action::Intercept(cmd(id)), now);
        };
        click(&mut p, 0);
        click(&mut p, 120);
        assert_eq!(fake.take(), [want(InterceptId(1))], "one message");
        assert_eq!(p.intercept.current(), Some(InterceptId(2)));
        // A click after the user had time to see the next one counts.
        click(&mut p, 600);
        assert_eq!(fake.take(), [want(InterceptId(2))]);
    }
}

/// QA-3124: a message that lands under the pointer in an empty view is as
/// unread as the next one of a queue.
#[test]
fn a_message_that_just_arrived_is_not_forwarded_by_a_click_already_under_way() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    let now = std::time::Instant::now();
    let cmd = Action::Intercept(InterceptCmd::ForwardItem(InterceptId(1)));
    act_at(&mut p, &fake, cmd, now);
    assert!(fake.take().is_empty());
    assert_eq!(p.intercept.current(), Some(InterceptId(1)));
}

/// QA-3124 for `Forward all`: the second half of a double click does not send
/// what arrived after the first, although the button is about it by then.
#[test]
fn a_double_click_on_forward_all_sends_what_was_there_at_the_first() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    for (id, path) in [(1, "/a"), (2, "/b"), (3, "/c")] {
        park_get(&mut p, &fake, id, path);
    }
    let t0 = std::time::Instant::now() + Duration::from_secs(5);
    let all = |id| Action::Intercept(InterceptCmd::ForwardAllUpto(InterceptId(id)));
    act_at(&mut p, &fake, all(3), t0);
    let first = [1, 2, 3].map(|i| Call::Forward(InterceptId(i), None));
    assert_eq!(fake.take(), first);
    let soon = |ms| t0 + Duration::from_millis(ms);
    park_get_at(&mut p, &fake, 4, "/d", soon(60));
    park_get_at(&mut p, &fake, 5, "/e", soon(70));
    act_at(&mut p, &fake, all(5), soon(120));
    assert!(fake.take().is_empty(), "4 and 5 are still held");
    act_at(&mut p, &fake, all(5), soon(600));
    assert_eq!(fake.take().len(), 2, "after a while it is a new click");

    // Where the shown message stays (a kept edit), the guard starts too.
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    type_text(&mut p, &fake, "X");
    fake.remove(InterceptId(1));
    let mut c = cx();
    p.intercept.on_notice(&resolved(1), Some(&fake), &mut c);
    assert!(p.intercept.kept(InterceptId(1)).is_some());
    park_get(&mut p, &fake, 2, "/b");
    let t0 = std::time::Instant::now() + Duration::from_secs(100);
    let soon = |ms| t0 + Duration::from_millis(ms);
    act_at(&mut p, &fake, all(2), t0);
    assert_eq!(fake.take(), [Call::Forward(InterceptId(2), None)]);
    assert_eq!(p.intercept.current(), Some(InterceptId(1)));
    park_get(&mut p, &fake, 3, "/c");
    for a in [all(3), Action::Intercept(InterceptCmd::ForwardAll)] {
        let (_, reqs) = act_at(&mut p, &fake, a, soon(120));
        assert_eq!(toasts(&reqs), [CHANGED]);
    }
    assert!(fake.take().is_empty(), "3 is still held");
    act_at(&mut p, &fake, all(3), soon(500));
    assert_eq!(fake.take(), [Call::Forward(InterceptId(3), None)]);
}

/// The message on screen left by itself: neither a click nor a key that was
/// meant for it touches the one that took its place.
#[test]
fn nothing_meant_for_a_message_that_left_reaches_the_next_one() {
    let two = InterceptId(2);
    let click = [
        InterceptCmd::ForwardItem(two),
        InterceptCmd::DropItem(two),
        InterceptCmd::ForwardAllUpto(two),
        InterceptCmd::ForwardKindUpto {
            group: 1,
            upto: two,
        },
        InterceptCmd::DropKindUpto {
            group: 1,
            upto: two,
        },
        InterceptCmd::LetPassOf {
            kind: 1,
            pass: true,
        },
        InterceptCmd::StopResponseOf { id: two, on: true },
    ];
    let key = [
        InterceptCmd::ForwardAll,
        InterceptCmd::ForwardKind,
        InterceptCmd::DropKind,
        InterceptCmd::LetPass,
        InterceptCmd::StopResponse,
        InterceptCmd::UndoEdit,
    ];
    let cmds = click.into_iter().chain(key).map(Action::Intercept);
    for a in cmds.chain([Action::Forward, Action::Drop]) {
        let fake = Fake::on();
        let mut p = shown(&fake);
        park_get(&mut p, &fake, 1, "/a");
        park_get(&mut p, &fake, 2, "/b");
        // Message 2 has an edit to lose.
        act(&mut p, &fake, row_click(1, true));
        type_text(&mut p, &fake, "X");
        act(&mut p, &fake, row_click(0, true));
        assert_eq!(p.intercept.kind_now().map(|k| k.0), Some(0));
        fake.remove(InterceptId(1));
        let t0 = std::time::Instant::now() + Duration::from_secs(1000);
        let mut c = ToolCx::at(None, t0);
        p.intercept.on_notice(&resolved(1), Some(&fake), &mut c);
        assert_eq!(p.intercept.kind_now(), Some((1, two)));
        let soon = t0 + Duration::from_millis(100);
        let (_, reqs) = act_at(&mut p, &fake, a.clone(), soon);
        assert_eq!(toasts(&reqs), [CHANGED], "{a:?}");
        assert!(fake.take().is_empty(), "{a:?}");
        assert!(fake.passes().is_empty(), "{a:?}");
        assert!(!p.intercept.stops_response(two), "{a:?}");
        assert!(p.intercept.is_edited(two), "{a:?}");
        // A moment later it is about message 2.
        let later = t0 + Duration::from_millis(500);
        let (_, reqs) = act_at(&mut p, &fake, a.clone(), later);
        assert!(!toasts(&reqs).contains(&CHANGED.to_owned()), "{a:?}");
    }
}

/// The row menu is about the message it was opened on.
#[test]
fn a_menu_opened_on_a_message_never_acts_on_the_next() {
    use crate::menu::MenuTarget;
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    let menu = |p: &Proxy| {
        p.context_menu(&MenuTarget::Keyboard)
            .unwrap_or_else(|| panic!("menu"))
    };
    let mut open = menu(&p);
    fake.remove(InterceptId(1));
    p.intercept.on_notice(&resolved(1), Some(&fake), &mut cx());
    // The open menu does not turn into the next message's, and what would
    // act on the one shown now is off.
    let paste = open.item(&Action::PasteClipboard).map(|i| i.disabled);
    assert_eq!(paste, Some(None), "it was on");
    assert!(open.refresh(menu(&p)));
    for a in [
        Action::PasteClipboard,
        Action::Intercept(InterceptCmd::LetPassWider),
    ] {
        let why = open.item(&a).and_then(|i| i.disabled);
        assert_eq!(why, Some(crate::menu::SUBJECT_LEFT), "{a:?}");
    }
    assert!(!open.refresh(menu(&p)), "once");
    let about = |a: &Action| {
        matches!(
            a,
            Action::Intercept(
                InterceptCmd::ForwardItem(_)
                    | InterceptCmd::DropItem(_)
                    | InterceptCmd::ForwardAllUpto(_)
                    | InterceptCmd::ForwardKindUpto { .. }
                    | InterceptCmd::DropKindUpto { .. }
                    | InterceptCmd::LetPassOf { .. }
                    | InterceptCmd::StopResponseOf { .. }
            )
        )
    };
    let rows: Vec<Action> = open.actions().into_iter().filter(about).collect();
    // `Forward all` was offered while both were held: it goes up to 2.
    assert_eq!(rows.len(), 7, "{rows:?}");
    for a in rows {
        if matches!(a, Action::Intercept(InterceptCmd::ForwardAllUpto(_))) {
            continue;
        }
        act(&mut p, &fake, a.clone());
        assert!(fake.take().is_empty(), "{a:?}");
        assert!(fake.passes().is_empty(), "{a:?}");
        assert!(!p.intercept.stops_response(InterceptId(2)), "{a:?}");
    }
    assert_eq!(p.intercept.current(), Some(InterceptId(2)));
}

/// A row whose number grew is still that row, by keyboard and by mouse.
#[test]
fn forward_all_in_the_menu_stays_selected_while_messages_arrive() {
    use crate::menu::{MenuTarget, Outcome};
    let fake = Fake::on();
    let mut p = shown(&fake);
    for (id, path) in [(1, "/a"), (2, "/b"), (3, "/c")] {
        park_get(&mut p, &fake, id, path);
    }
    let menu = |p: &Proxy| {
        p.context_menu(&MenuTarget::Keyboard)
            .unwrap_or_else(|| panic!("menu"))
    };
    let all = |id| Action::Intercept(InterceptCmd::ForwardAllUpto(InterceptId(id)));
    let mut open = menu(&p);
    assert!(open.select_action(&all(3)));
    let row = open.actions().iter().position(|a| *a == all(3));
    let row = row.unwrap_or_else(|| panic!("no row"));
    let drawn = [(0, 4, row)];
    open.note_drawn(&drawn);
    park_get(&mut p, &fake, 4, "/d");
    assert!(open.refresh(menu(&p)));
    open.note_drawn(&drawn);
    assert_eq!(open.selected_action(), Some(all(4)));
    assert_eq!(
        open.handle(&Action::ActivateMenuRow { level: 0, row }),
        Outcome::Run(all(4))
    );
}

/// Enter meant for the message that just left ticks nothing in the chooser.
#[test]
fn enter_right_after_the_last_message_left_lets_nothing_pass() {
    let fake = Fake::on();
    let mut p = seen_two(&fake);
    park_get(&mut p, &fake, 1, "/a");
    fake.remove(InterceptId(1));
    let t0 = std::time::Instant::now() + Duration::from_secs(1000);
    let mut c = ToolCx::at(None, t0);
    p.intercept.on_notice(&resolved(1), Some(&fake), &mut c);
    assert_eq!(p.intercept.current(), None);
    let soon = t0 + Duration::from_millis(100);
    let (_, reqs) = act_at(&mut p, &fake, Action::Confirm, soon);
    assert_eq!(toasts(&reqs), [CHANGED]);
    assert!(fake.passes().is_empty());
    // A moment later Enter is about the list.
    let later = t0 + Duration::from_millis(500);
    act_at(&mut p, &fake, Action::Confirm, later);
    assert_eq!(fake.passes().len(), 1);
}

/// The status bar's `forward` names the message it was drawn for, so the
/// second half of a slow double click does not send the next one.
#[test]
fn the_status_bars_forward_is_about_the_message_shown() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    let t0 = std::time::Instant::now() + Duration::from_secs(5);
    for ms in [0, 250] {
        let Some(a) = p.aimed(&Action::Forward) else {
            panic!("not aimed");
        };
        act_at(&mut p, &fake, a, t0 + Duration::from_millis(ms));
    }
    assert_eq!(fake.take(), [Call::Forward(InterceptId(1), None)]);
    let mut s = state_with(p, true);
    let (_, hits) = draw(&mut s, 160, 45);
    for cmd in [InterceptCmd::ForwardItem, InterceptCmd::DropItem] {
        let want = Action::Intercept(cmd(InterceptId(2)));
        let button = HitTarget::Button(Box::new(want));
        assert!(find(&hits, 160, 45, &button).is_some(), "{button:?}");
    }
}

/// Two kept edits: a double click on `Discard the edit`, through the mouse
/// and the redrawn screen, discards one. Quitting names what is left.
#[test]
fn a_double_click_on_discard_leaves_the_second_edit() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    park_get(&mut p, &fake, 2, "/b");
    for i in [0, 1] {
        act(&mut p, &fake, row_click(i, true));
        type_text(&mut p, &fake, "X");
    }
    for id in [1, 2] {
        fake.remove(InterceptId(id));
        p.intercept.on_notice(&resolved(id), Some(&fake), &mut cx());
    }
    p.intercept.show(InterceptId(1), Some(&fake));
    let mut s = state_with(p, true);
    s.proxy.pending = 0;
    let lost = |s: &AppState| -> Vec<String> {
        let held = s.held().into_iter();
        held.filter(|l| l.contains("kept edit")).collect()
    };
    assert_eq!(lost(&s), ["2 kept edits will be lost"]);
    let button = |id| {
        let cmd = InterceptCmd::DiscardItem(InterceptId(id));
        HitTarget::ReleaseButton(Box::new(Action::Intercept(cmd)))
    };
    let (_, hits) = draw(&mut s, 120, 40);
    let Some((column, row)) = find(&hits, 120, 40, &button(1)) else {
        panic!("no Discard button");
    };
    let mut clicks = crate::hit::ClickTracker::default();
    for want in [1, 2] {
        let (_, hits) = draw(&mut s, 120, 40);
        assert_eq!(hits.hit(column, row), Some(&button(want)));
        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        ] {
            let ev = MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            };
            if let Some(a) = clicks.translate(&ev, &hits) {
                s.apply(a);
            }
        }
    }
    assert_eq!(lost(&s), ["1 kept edit will be lost"]);
}

/// Kinds come and go; the switches of the checklist stay under the pointer.
#[test]
fn the_checklist_keeps_its_rows_while_kinds_come_and_go() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    polls(&mut p, &fake);
    act(&mut p, &fake, Action::Intercept(InterceptCmd::LetPass));
    let Some(rule) = fake.passes().first().map(|r| r.id) else {
        panic!("no rule");
    };
    let mut s = state_with(p, true);
    let rows = |s: &mut AppState| {
        let (_, hits) = draw(s, 120, 40);
        [
            InterceptCmd::TakeBack(rule),
            InterceptCmd::StopStatic,
            InterceptCmd::ToggleResponses,
            InterceptCmd::ToggleWs,
            InterceptCmd::StopNew,
        ]
        .map(|c| {
            let button = HitTarget::Button(Box::new(Action::Intercept(c)));
            find(&hits, 120, 40, &button).unwrap_or_else(|| panic!("no {c:?}"))
        })
    };
    let before = rows(&mut s);
    for (id, path) in [(5, "/new"), (6, "/other"), (7, "/third")] {
        let msg = get(path);
        let url = format!("http://example.com{path}");
        s.handle_notice(EngineNotice::InterceptQueued {
            summary: Box::new(summary(id, InterceptKind::Request, &msg, &url)),
            pending: 5,
        });
        assert_eq!(rows(&mut s), before, "{path}");
    }
    // Down to one message, and `Forward all` still has its row.
    for id in 1..=6 {
        s.handle_notice(resolved(id));
    }
    assert_eq!(rows(&mut s), before);
}

/// Taking a rule back while another still lets the kind pass says so.
#[test]
fn a_wider_rule_is_named_when_a_kind_does_not_stop_again() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    polls(&mut p, &fake);
    let pass = Action::Intercept(InterceptCmd::LetPass);
    let Some((kind, _)) = p.intercept.kind_now() else {
        panic!("no kind shown");
    };
    // The host's rule first, then the kind's own.
    for width in [2, 0] {
        let wide = InterceptCmd::LetPassWidth { kind, width };
        act(&mut p, &fake, Action::Intercept(wide));
    }
    assert_eq!(fake.passes().len(), 2);
    let (_, reqs) = act(&mut p, &fake, pass.clone());
    assert_eq!(
        toasts(&reqs),
        ["A wider rule lets it pass · take that back"]
    );
    let left = fake.passes();
    assert!(matches!(
        left.as_slice(),
        [Pass {
            rule: PassRule::Origin(_),
            ..
        }]
    ));
    let (_, reqs) = act(&mut p, &fake, pass);
    assert_eq!(toasts(&reqs), ["Stops again · everything to example.com"]);
    assert!(fake.passes().is_empty());
}

/// The label flips under the pointer: a double click on `Let this kind pass`
/// lets it pass, one on `Stop these` leaves intercept on.
#[test]
fn a_double_click_on_a_button_that_flips_is_one_click() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    polls(&mut p, &fake);
    let Some((kind, _)) = p.intercept.kind_now() else {
        panic!("no kind shown");
    };
    let t0 = std::time::Instant::now() + Duration::from_secs(5);
    let soon = t0 + Duration::from_millis(120);
    for (pass, now) in [(true, t0), (false, soon)] {
        let cmd = InterceptCmd::LetPassOf { kind, pass };
        act_at(&mut p, &fake, Action::Intercept(cmd), now);
    }
    assert_eq!(fake.passes().len(), 1);

    let fake = Fake::default();
    let mut p = seen_two(&fake);
    for (on, now) in [(true, t0), (false, soon)] {
        let cmd = InterceptCmd::SetEnabled(on);
        act_at(&mut p, &fake, Action::Intercept(cmd), now);
    }
    assert!(fake.enabled.get());
}

/// The last message goes and the chooser takes its place: the second click
/// does not land on one of its switches.
#[test]
fn a_double_click_on_the_last_message_changes_no_switch() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    let t0 = std::time::Instant::now() + Duration::from_secs(5);
    let one = InterceptCmd::ForwardItem(InterceptId(1));
    act_at(&mut p, &fake, Action::Intercept(one), t0);
    let soon = t0 + Duration::from_millis(120);
    for cmd in [
        InterceptCmd::StopNew,
        InterceptCmd::ToggleResponses,
        InterceptCmd::SetEnabled(false),
    ] {
        let (_, reqs) = act_at(&mut p, &fake, Action::Intercept(cmd), soon);
        assert_eq!(toasts(&reqs), [CHANGED], "{cmd:?}");
    }
    assert!(fake.stops_new() && fake.enabled.get() && !fake.responses.get());
}

/// Find works on the edit, so the edit is what it shows.
#[test]
fn opening_find_leaves_the_message_before_the_edit() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    type_text(&mut p, &fake, "X");
    act(&mut p, &fake, Action::Intercept(InterceptCmd::ShowBefore));
    let before = |p: &Proxy| p.intercept.current_loaded().map(|l| l.before.is_some());
    assert_eq!(before(&p), Some(true));
    act(&mut p, &fake, Action::Find(crate::action::FindCmd::Open));
    assert_eq!(before(&p), Some(false));
}

/// While the message before the edit is on screen, the button says what goes.
#[test]
fn forward_names_the_edit_while_the_message_before_it_is_shown() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    park_get(&mut p, &fake, 1, "/a");
    type_text(&mut p, &fake, "X");
    act(&mut p, &fake, Action::Intercept(InterceptCmd::ShowBefore));
    let mut s = state_with(p, true);
    let (screen, _) = draw(&mut s, 120, 40);
    assert!(screen.contains("▶ Send edit"), "{screen}");
}

/// Rule 10: the dispatcher's tree says what the screen says while the proxy
/// is stopped.
#[test]
fn the_dispatchers_tree_knows_that_the_proxy_is_stopped() {
    use crate::engine::ListenerState;
    let mut p = shown(&Fake::on());
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 8080));
    let mut say = |state| {
        let n = EngineNotice::Listener(state);
        p.intercept.on_notice(&n, None, &mut cx());
        let tree = super::intercept_render::lens_tree(&p.intercept);
        tree.resolve
            .iter()
            .any(|(_, _, a)| *a == Action::RestartProxy)
    };
    assert!(!say(ListenerState::Starting(addr)));
    let reason = "port in use".to_owned();
    assert!(say(ListenerState::Stopped { addr, reason }));
    assert!(say(ListenerState::Starting(addr)), "starting again");
    assert!(!say(ListenerState::Running(addr)));
}

/// The keyboard has no button that moves under the hand: three presses
/// forward three.
#[test]
fn the_forward_key_repeats_without_a_pause() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    for (id, path) in [(1, "/a"), (2, "/b"), (3, "/c")] {
        park_get(&mut p, &fake, id, path);
    }
    let now = std::time::Instant::now() + Duration::from_secs(5);
    for _ in 0..3 {
        act_at(&mut p, &fake, Action::Forward, now);
    }
    assert_eq!(
        fake.take(),
        [1, 2, 3].map(|i| Call::Forward(InterceptId(i), None))
    );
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
    assert_eq!(p.focused_title(), "Kinds");
    for pane in 0..4 {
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
        park_get(&mut p, &fake, i, &format!("/a{i}"));
    }
    p.intercept.set_queue_rows(3);
    p.intercept.scroll_list(QUEUE, 6);
    assert_eq!(p.intercept.queue_top(), 6);
    assert_eq!(p.intercept.current(), Some(InterceptId(1)));
    p.intercept.scroll_list(QUEUE, 100);
    assert_eq!(p.intercept.queue_top(), 9, "clamped to the last page");
    p.intercept.scroll_list(QUEUE, -100);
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
    // The queue is the engine's, so nothing is listed here.
    assert_eq!(s.tools[ToolId::Proxy.index()].focused_title(), "Held");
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
    s.apply(Action::SelectTab(ToolId::Apprentice.tab()));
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
    assert!(screen.contains("Turn on"), "{screen}");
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

/// The Held states of the captures, by scenario name.
pub(crate) fn held_capture_state(name: &str) -> AppState {
    let fake = Fake::on();
    if name == "chooser" {
        fake.enabled.set(false);
        let p = seen_two(&fake);
        return state_with(p, false);
    }
    let mut p = shown(&fake);
    match name {
        "kinds" => polls(&mut p, &fake),
        "let-pass" => {
            polls(&mut p, &fake);
            act(&mut p, &fake, Action::Intercept(InterceptCmd::LetPass));
        }
        "edited" | "gave-up" => {
            polls(&mut p, &fake);
            type_text(&mut p, &fake, "X");
        }
        "answers" => {
            *fake.request.borrow_mut() = Some(HttpMessage::request(LOGIN.to_vec()));
            let resp = HttpMessage::response(
                b"HTTP/1.1 302 Found\r\nLocation: /home\r\nContent-Length: 0\r\n\r\n".to_vec(),
            );
            let url = "http://example.com/login";
            let s = summary(1, InterceptKind::Response, &resp, url);
            park(&mut p, &fake, s, resp);
        }
        // What a hostile page can put in a row: escapes, a long path, a
        // long host, wide characters, more kinds than rows.
        _ => {
            let host = format!("http://{}.example", "h".repeat(200));
            for (id, path) in [
                (1, format!("/{}", "A".repeat(3000))),
                (2, "/\u{1b}[2J\u{202e}evil".to_owned()),
                (
                    3,
                    "/\u{6f22}\u{5b57}\u{6f22}\u{5b57}?q=\u{1f642}".to_owned(),
                ),
            ] {
                let msg = get(&path);
                let s = summary(id, InterceptKind::Request, &msg, &format!("{host}{path}"));
                park(&mut p, &fake, s, msg);
            }
            for id in 4..60 {
                park_get(
                    &mut p,
                    &fake,
                    id,
                    &format!("/kind-{}x", "a".repeat(id as usize)),
                );
            }
        }
    }
    if name == "gave-up" {
        fake.remove(InterceptId(1));
        let mut c = cx();
        p.intercept.on_notice(
            &EngineNotice::InterceptResolved {
                id: InterceptId(1),
                action: InterceptAction::ClientGone,
                pending: 3,
            },
            Some(&fake),
            &mut c,
        );
    }
    // Looked at for a while: the verbs are not held back.
    if let Some(id) = p.intercept.current() {
        p.intercept.show(id, Some(&fake));
    }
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
        assert!(screen.contains("▶ Forward"), "{screen}");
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
        assert!(screen.contains("Socket message to the server"), "{screen}");
        assert!(screen.contains("ws:binary /socket"), "{screen}");
        assert!(screen.contains("\\x00\\x01ping\\xff"), "{screen}");
        // Regression: `wss://` over an `https` target is the same place,
        // so no `· to …` note (every WebSocket item showed one).
        assert!(!screen.contains("goes to"), "{screen}");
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
    assert!(screen.contains("Response · 302"), "{screen}");
    assert!(screen.contains("← GET  /login"), "{screen}");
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
    // lens it is on the Held rule (QA-2749), whole at 140 columns; beside
    // the kinds at 120 it loses its last part, never half a word.
    let (wide, _) = draw(&mut s, 140, 24);
    assert!(
        wide.contains("! Content-Length 12 ≠ body 16 · M-K fixes · connection will close"),
        "{wide}"
    );
    let (mid, _) = draw(&mut s, 120, 24);
    assert!(
        mid.contains("! Content-Length 12 ≠ body 16 · M-K fixes ━"),
        "{mid}"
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
    assert!(last.contains("! Content-L"), "{last}");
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
    // Both are of one kind: its line, then the two messages.
    act(&mut p, &fake, row_click(2, true));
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
    // The left segment names the pane with the keys, not `Proxy ›
    // Intercept`; with room the held request's keys still lead.
    let (screen, _) = draw(&mut s, 200, 24);
    let last = screen.lines().last().unwrap_or_default().to_owned();
    assert!(last.starts_with(" Message │"), "{last}");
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
    assert_eq!(s.tools[ToolId::Proxy.index()].focused_title(), "Message");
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
    assert!(screen.contains("goes to https://10.0.0.5:8443"), "{screen}");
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
    // What was pressed, not what is drawn there now: message 1 is gone, so
    // that says so and sends nothing.
    let HitTarget::ReleaseButton(pressed) = fwd(1) else {
        panic!("a release button");
    };
    assert_eq!(up, Some(*pressed));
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
    assert_eq!(
        toasts(&reqs),
        [
            "Edit kept · the message left the queue",
            "Forwarded 2 messages"
        ]
    );
    // The late notices find nothing left to resolve: no second forward, no
    // resurrected rows. The kept edit learns why it stayed behind.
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
    assert!(c.take_requests().is_empty(), "said once");
    assert!(fake.take().is_empty());
    let ids: Vec<u64> = p.intercept.queue().iter().map(|s| s.id.0).collect();
    assert_eq!(ids, [2], "only the kept edit");
    assert_eq!(p.intercept.kept(InterceptId(2)), Some(KeptWhy::TimedOut));
    assert_eq!(p.intercept.loaded_count(), 1);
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
        [
            "Edit kept · the message left the queue",
            "Intercept off · 1 held forwarded, 1 edited · {lens.traffic} shows it"
        ]
    );
    // Item 1's notice comes after the rest was cleared: its edit is there
    // and learns why.
    let mut c = cx();
    p.intercept.on_notice(&resolved(1), Some(&fake), &mut c);
    assert!(c.take_requests().is_empty(), "said once");
    assert_eq!(p.intercept.kept(InterceptId(1)), Some(KeptWhy::GaveUp));
    assert!(p.intercept.is_edited(InterceptId(1)));
}

/// QA-3125: kept edits are bounded; the one on screen never goes.
#[test]
fn kept_edits_are_bounded_and_the_oldest_hidden_one_goes() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    let n = MAX_KEPT as u64 + 1;
    for id in 1..=n {
        park_get(&mut p, &fake, id, &format!("/a{id}"));
    }
    for i in 0..n {
        act(&mut p, &fake, row_click(i, true));
        type_text(&mut p, &fake, "X");
    }
    act(&mut p, &fake, row_click(0, true));
    let mut c = cx();
    for id in 1..=n {
        fake.remove(InterceptId(id));
        p.intercept.on_notice(
            &EngineNotice::InterceptResolved {
                id: InterceptId(id),
                action: InterceptAction::ClientGone,
                pending: 0,
            },
            Some(&fake),
            &mut c,
        );
    }
    assert_eq!(p.intercept.queue().len(), MAX_KEPT);
    assert_eq!(p.intercept.current(), Some(InterceptId(1)), "on screen");
    assert_eq!(p.intercept.kept(InterceptId(2)), None, "the oldest hidden");
    let said = toasts(&c.take_requests());
    assert_eq!(
        said.last().map(String::as_str),
        Some("The oldest kept edit was discarded")
    );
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
        park_get(&mut p, &fake, id, &format!("/a{id}"));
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
        p.intercept.on_tick(now, Some(&fake));
    }
    // Only the waits on screen tick on.
    let next = p.intercept.deadline();
    assert!(next.is_some_and(|at| at > now), "{next:?}");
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
    let disabled = |m: &crate::menu::Menu, a: &Action| {
        let i = m.item(a).unwrap_or_else(|| panic!("no {a:?}"));
        i.disabled
    };
    let m = menu(&p);
    crate::menu::tests::assert_in_palette(&m);
    let forward_all = Action::Intercept(InterceptCmd::ForwardAll);
    for a in [Action::Forward, Action::Drop, forward_all.clone()] {
        assert_eq!(disabled(&m, &a), Some("nothing intercepted"), "{a:?}");
    }
    park_get(&mut p, &fake, 1, "/a");
    // The rows carry what they are about, and show the keys of the verbs.
    let m = menu(&p);
    let one = InterceptId(1);
    let forward = Action::Intercept(InterceptCmd::ForwardItem(one));
    assert_eq!(m.actions().first(), Some(&forward), "Forward first");
    for (a, key) in [
        (forward.clone(), Some(Action::Forward)),
        (
            Action::Intercept(InterceptCmd::DropItem(one)),
            Some(Action::Drop),
        ),
        (
            Action::Intercept(InterceptCmd::ForwardAllUpto(one)),
            Some(Action::Intercept(InterceptCmd::ForwardAll)),
        ),
        (Action::SendToRecast, None),
    ] {
        assert_eq!(disabled(&m, &a), None, "{a:?}");
        let chord = m.item(&a).and_then(|i| i.chord.as_deref().cloned());
        assert_eq!(chord, key, "{a:?}");
    }
    // The longest menu still fits an 80x24 screen without scrolling.
    assert!(m.entries().len() + 2 <= 24, "{} rows", m.entries().len());
    // The message editor's items follow (editable: Paste is on).
    assert_eq!(disabled(&m, &Action::PasteClipboard), None);
    assert_eq!(disabled(&m, &Action::Cut), Some(NO_SELECTION));
    // Running the row forwards the item.
    act(&mut p, &fake, forward);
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
            Action::Save(crate::menu::SAVE_REQUEST),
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

/// P-DE-9: a held request is saved as it stands in the editor, from the
/// same menu row as in Traffic and Recast.
#[test]
fn a_held_request_is_saved_as_edited() {
    use crate::menu::MenuTarget;
    use crate::tools::Sources;
    let fake = Fake::on();
    let mut p = shown(&fake);
    assert!(p.save_source().is_none(), "nothing held");
    park_get(&mut p, &fake, 1, "/a");
    p.intercept.panes_mut().set_focus(MESSAGE);
    type_text(&mut p, &fake, "X");
    let m = p
        .context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("menu"));
    let row = m.item(&Action::Save(crate::menu::SAVE_REQUEST));
    assert_eq!(row.map(|i| i.disabled), Some(None));
    let s = p.save_source().unwrap_or_else(|| panic!("a source"));
    let raw = s.request.map(|r| r.as_bytes().to_vec()).unwrap_or_default();
    assert!(raw.starts_with(b"XGET /a "), "{raw:?}");
    assert!(s.response.is_none());
}

/// P-DE-8: a held request is shown pretty without touching it, and typing
/// goes back to raw first.
#[test]
fn a_held_request_is_shown_pretty_and_typing_returns_to_raw() {
    let fake = Fake::on();
    let mut p = shown(&fake);
    let req = HttpMessage::request(
        b"POST /a HTTP/1.1\r\nHost: example.com\r\nContent-Length: 13\r\n\r\n{\"a\":[1,2,3]}"
            .to_vec(),
    );
    let s = summary(1, InterceptKind::Request, &req, "http://example.com/a");
    park(&mut p, &fake, s, req.clone());
    p.intercept.panes_mut().set_focus(MESSAGE);
    let shown = |p: &Proxy| {
        let l = p.intercept.current_loaded();
        l.is_some_and(|l| l.editor.pretty_shown())
    };
    act(&mut p, &fake, Action::View(crate::action::ViewCmd::Pretty));
    assert!(shown(&p));
    type_text(&mut p, &fake, "X");
    assert!(!shown(&p), "raw again");
    let l = p.intercept.current_loaded().unwrap();
    assert_eq!(l.editor.message().as_bytes(), req.as_bytes());
}

/// P-DE-8 with Show before and Undo: the message before the edit has no
/// view switch, a view goes to the edit, and Undo works in the pretty view.
#[test]
fn the_pretty_view_is_the_edits_and_undo_works_in_it() {
    use crate::action::ViewCmd;
    let fake = Fake::on();
    let mut p = shown(&fake);
    let req = HttpMessage::request(
        b"POST /a HTTP/1.1\r\nHost: example.com\r\nContent-Length: 13\r\n\r\n{\"a\":[1,2,3]}"
            .to_vec(),
    );
    let s = summary(1, InterceptKind::Request, &req, "http://example.com/a");
    park(&mut p, &fake, s, req.clone());
    p.intercept.panes_mut().set_focus(MESSAGE);
    type_text(&mut p, &fake, "X");
    assert_eq!(p.intercept.switch().len(), 2);
    act(&mut p, &fake, Action::Intercept(InterceptCmd::ShowBefore));
    assert!(p.intercept.switch().is_empty(), "before the edit: raw only");
    act(&mut p, &fake, Action::View(ViewCmd::Pretty));
    let l = p.intercept.current_loaded().unwrap();
    assert!(l.before.is_none() && l.editor.pretty_shown() && l.is_edited());
    act(&mut p, &fake, Action::Intercept(InterceptCmd::UndoEdit));
    let l = p.intercept.current_loaded().unwrap();
    assert!(!l.is_edited() && l.editor.pretty_shown());
    assert_eq!(l.editor.message().as_bytes(), req.as_bytes());
}

/// A held JSON request with one change typed at its start.
fn edited_json(fake: &Fake) -> (Proxy, HttpMessage) {
    let mut p = shown(fake);
    let req = HttpMessage::request(
        b"POST /a HTTP/1.1\r\nHost: example.com\r\nContent-Length: 13\r\n\r\n{\"a\":[1,2,3]}"
            .to_vec(),
    );
    let s = summary(1, InterceptKind::Request, &req, "http://example.com/a");
    park(&mut p, fake, s, req.clone());
    p.intercept.panes_mut().set_focus(MESSAGE);
    type_text(&mut p, fake, "X");
    (p, req)
}

/// On a narrow message `pretty` steps aside: before `raw` and before the
/// title or the framing warning. While it is on it stays as long as the
/// switch does, and the title says which view it is without the switch.
#[test]
fn pretty_steps_aside_on_a_narrow_message_unless_it_is_on() {
    use crate::action::ViewCmd;
    let tab = |view| {
        let response = false;
        HitTarget::Button(Box::new(Action::MessageView { response, view }))
    };
    // Up to 99 columns the message has the full width.
    let look = |pretty: bool| -> Vec<(u16, bool, bool, String)> {
        let at = |w| {
            let fake = Fake::on();
            let (mut p, _) = edited_json(&fake);
            // A framing warning takes most of the rule.
            p.intercept.set_auto_length(false);
            let ctrl = Mods {
                ctrl: true,
                ..Mods::NONE
            };
            act(&mut p, &fake, Action::Key(KeyChord::new(ctrl, Key::End)));
            // Still JSON, so it can be drawn pretty.
            type_text(&mut p, &fake, " ");
            if pretty {
                act(&mut p, &fake, Action::View(ViewCmd::Pretty));
            }
            let (screen, hits) = draw(&mut state_with(p, true), w, 24);
            let has = |view| find(&hits, w, 24, &tab(view)).is_some();
            (w, has(ViewCmd::Raw), has(ViewCmd::Pretty), screen)
        };
        (60..100).map(at).collect()
    };
    let off = look(false);
    for (w, raw, pretty, screen) in &off {
        assert!(screen.contains("Request · edited"), "{w}\n{screen}");
        let fact = "! Content-Length 13 ≠ body 14";
        assert!(screen.contains(fact), "{w}: the warning stays\n{screen}");
        assert!(*raw || !*pretty, "{w}: raw goes last\n{screen}");
    }
    let stepped = off.iter().filter(|(_, raw, pretty, _)| *raw && !*pretty);
    assert!(stepped.count() > 0, "no width where only pretty is gone");
    let on = look(true);
    for (w, raw, pretty, screen) in &on {
        assert_eq!(raw, pretty, "{w}: the lit view stays\n{screen}");
        // The switch says it, or the title does.
        assert!(*pretty || screen.contains("· pretty view"), "{w}\n{screen}");
        assert!(*pretty || *w < 70, "{w}: no way back\n{screen}");
    }
}

/// Whatever is pressed on the view switch and `Show before`, in any order,
/// Forward sends the edit as typed, and after Undo the message as it came.
#[test]
fn the_view_switch_never_loses_or_changes_an_edit() {
    use crate::action::ViewCmd;
    let looks = [
        Action::View(ViewCmd::Pretty),
        Action::View(ViewCmd::Raw),
        Action::Intercept(InterceptCmd::ShowBefore),
    ];
    let n = looks.len();
    for way in 0..n.pow(4) {
        for undo in [None, Some(0), Some(2), Some(4)] {
            let fake = Fake::on();
            let (mut p, req) = edited_json(&fake);
            let edit = [b"X", req.as_bytes()].concat();
            let mut undone = false;
            for step in 0..=4 {
                if undo == Some(step) {
                    act(&mut p, &fake, Action::Intercept(InterceptCmd::UndoEdit));
                    undone = true;
                }
                if step < 4 {
                    let look = &looks[way / n.pow(step) % n];
                    act(&mut p, &fake, look.clone());
                }
                let l = p.intercept.current_loaded().unwrap();
                let want = if undone { req.as_bytes() } else { &edit[..] };
                assert_eq!(l.editor.message().as_bytes(), want, "{way} {undo:?} {step}");
            }
            act(&mut p, &fake, Action::Forward);
            let want = (!undone).then(|| edit.clone());
            assert_eq!(
                fake.take(),
                [Call::Forward(InterceptId(1), want)],
                "{way} {undo:?}"
            );
        }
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
        screen.contains("Request · rule no-gzip applied"),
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
    use hexe_core::tree::NodeKey;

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
        check(&p, "empty");
        check(&seen_two(&Fake::default()), "the chooser");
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
                // The message role's view switch: a look at the bytes.
                if matches!(a.name.as_str(), "view.raw" | "view.pretty") {
                    assert_eq!(a.agent, hexe_core::tree::AgentExposure::Read);
                    continue;
                }
                // The message role's bottom bar: find is `read`.
                if crate::ui::roles::message::find::agent_readable(a.name.as_str()) {
                    continue;
                }
                assert_eq!(a.agent, hexe_core::tree::AgentExposure::Never);
                // (The bar's replace and options: counted by its own tests.)
                // `field.expand` is the field role's.
                if a.name.as_str().starts_with("find.")
                    || a.name.as_str() == crate::ui::roles::field::EXPAND
                {
                    continue;
                }
                n += 1;
            }
        }
        assert!(n >= 8, "the bars, the rows, the lists: {n}");
        let focus = v.focus();
        let last = focus.last().map(|n| n.key.clone());
        // The kind of one message is one row.
        assert_eq!(last, Some(NodeKey::slot("kind-0")));
    }

    /// Nothing held: no Forward and no Drop, the switch instead.
    #[test]
    fn nothing_held_offers_the_switch_and_no_forward() {
        let fake = Fake::on();
        let v = view_of(&shown(&fake));
        let has = |key| {
            let mut all = v.tree().preorder();
            all.any(|n| n.key == NodeKey::slot(key))
        };
        assert!(!has("forward") && !has("drop"));
        assert!(has("switch") && has("responses") && has("sockets"));
    }

    /// The chooser's tree: a tick a kind, and the other switches.
    #[test]
    fn chooser_tree_snapshot() {
        let v = view_of(&seen_two(&Fake::default()));
        assert_eq!(v.tree().problems(), [], "build problems");
        insta::assert_snapshot!("tree__held__chooser", crate::tree::snapshot(v.tree()));
    }

    /// A kind of one has no list of its own.
    #[test]
    fn a_kind_of_one_is_drawn_once() {
        let fake = Fake::on();
        let mut p = shown(&fake);
        park_get(&mut p, &fake, 1, "/only");
        let mut s = state_with(p, true);
        let (screen, _) = draw(&mut s, 200, 50);
        let rows = screen.lines().filter(|l| l.contains("GET  /only"));
        assert_eq!(rows.count(), 1, "{screen}");
        assert!(!screen.contains("Forward these"), "{screen}");
    }

    /// The kinds on the left bar, a kind's messages beside the shown one.
    #[test]
    fn kinds_page_at_every_size() {
        for (w, h) in [(80, 24), (100, 30), (120, 40), (200, 60)] {
            let fake = Fake::on();
            let mut p = shown(&fake);
            polls(&mut p, &fake);
            let mut s = state_with(p, true);
            let (screen, _) = draw(&mut s, w, h);
            assert!(screen.contains("Forward these 3"), "{screen}");
            assert_eq!(screen.contains("Passes by itself"), w >= 100, "{screen}");
            insta::assert_snapshot!(format!("held_kinds_{w}x{h}"), screen);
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
        assert!(screen.contains("Stopped"), "{screen}");
    }
}

/// PLAYTESTFIX-10: a held request is saved as Forward would relay it: an
/// edit's length follows Auto length, https is named, and a message too
/// large to edit is saved whole, not as the part the viewer holds.
#[test]
fn a_held_request_is_saved_as_it_would_be_forwarded() {
    use crate::tools::Sources;
    let fake = Fake::on();
    let post = |body: &str| {
        let head = format!(
            "POST /a HTTP/1.1\r\nHost: example.com\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        HttpMessage::request([head.as_bytes(), body.as_bytes()].concat())
    };
    let saved = |p: &Proxy| {
        let s = p.save_source().unwrap_or_else(|| panic!("a source"));
        let raw = s.request.map(|r| r.as_bytes().to_vec()).unwrap_or_default();
        (raw, s.https)
    };
    for (auto, length) in [(true, "Content-Length: 4"), (false, "Content-Length: 3")] {
        let mut p = shown(&fake);
        fake.queue.borrow_mut().clear();
        let msg = post("a=1");
        let s = summary(1, InterceptKind::Request, &msg, "http://example.com/a");
        park(&mut p, &fake, s, msg.clone());
        assert_eq!(saved(&p), (msg.as_bytes().to_vec(), false), "unedited");
        p.intercept.set_auto_length(auto);
        p.intercept.panes_mut().set_focus(MESSAGE);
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
        type_text(&mut p, &fake, "7");
        let raw = String::from_utf8_lossy(&saved(&p).0).into_owned();
        assert!(
            raw.ends_with("\r\n\r\na=17") && raw.contains(length),
            "{raw}"
        );
    }
    fake.queue.borrow_mut().clear();
    let mut p = shown(&fake);
    let big = post(&"a".repeat(intercept::EDIT_LIMIT + 1));
    let mut s = summary(2, InterceptKind::Request, &big, "https://example.com/a");
    s.target = Target::new(Scheme::Https, "example.com", 443);
    park(&mut p, &fake, s, big.clone());
    let (raw, https) = saved(&p);
    assert!(https);
    assert!(raw == big.as_bytes(), "{} B saved", raw.len());
}
