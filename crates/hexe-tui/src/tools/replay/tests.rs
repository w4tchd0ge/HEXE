//! Replay as, driven over a stand-in engine that plans with the real
//! planner and only writes down what it was asked to send.
#![allow(clippy::unwrap_used, clippy::expect_used)] // tests fail loudly

use std::cell::{Cell, RefCell};
use std::time::{Instant, SystemTime};

use hexe_core::creds::Secret;
use hexe_core::net::{Client, ClientConfig, Scheme};
use hexe_core::recast::CastGate;
use hexe_core::replay::{compare, IdentityFile, Replayer};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};
use hexe_core::send::SendEngine;

use super::*;
use crate::testkit::driver::App;
use crate::theme::Depth;

const ORIGIN: &str = "https://shop.test";

struct Fake {
    replayer: Replayer,
    ids: RefCell<IdentityFile>,
    asked: RefCell<Option<ReplaySource>>,
    sent: RefCell<Vec<(ReplayPlan, Option<Target>)>>,
    next: Cell<RequestId>,
    stopped: Cell<bool>,
}

impl Fake {
    fn new(scope: Scope) -> Self {
        let client = Client::new(ClientConfig::default()).unwrap();
        let mut ids = IdentityFile::default();
        for name in ["admin", "user"] {
            ids.put(who(name, "session")).unwrap();
        }
        Self {
            replayer: Replayer::new(SendEngine::new(client)).with_scope(SharedScope::new(scope)),
            ids: RefCell::new(ids),
            asked: RefCell::default(),
            sent: RefCell::default(),
            next: Cell::new(0),
            stopped: Cell::new(false),
        }
    }

    fn id(&self) -> RequestId {
        self.next.set(self.next.get() + 1);
        self.next.get()
    }

    /// The answer to the last `prepare`.
    fn prepared(&self) -> ReplayNotice {
        let Some(ReplaySource::Message {
            request,
            target,
            answer,
            row,
            sent,
            ..
        }) = self.asked.borrow().clone()
        else {
            panic!("nothing asked");
        };
        let ids = self.ids.borrow().for_target(&target);
        let mut plan = self.replayer.plan(&target, &request, &ids, &ids).unwrap();
        plan.original = answer;
        plan.parent = row;
        ReplayNotice::Prepared {
            request: self.next.get(),
            result: Ok(Box::new(Prepared {
                request,
                sent,
                elapsed: Some(Duration::from_millis(41)),
                plan,
            })),
        }
    }
}

impl ReplayApi for Fake {
    fn prepare(&self, source: ReplaySource) -> RequestId {
        *self.asked.borrow_mut() = Some(source);
        self.id()
    }
    fn check(&self, plan: &ReplayPlan, accepted: Option<&Target>) -> Result<(), ReplayError> {
        self.replayer.check(plan, CastGate::Enforced(accepted))
    }
    fn send(&self, plan: ReplayPlan, accepted: Option<Target>) -> RequestId {
        self.sent.borrow_mut().push((plan, accepted));
        self.id()
    }
    fn cancel(&self) {
        self.stopped.set(true);
    }
    fn put(&self, identity: Identity) -> Result<(), IdentityError> {
        self.ids.borrow_mut().put(identity)
    }
    fn remove(&self, name: &str, origin: &str, hosts: &[String]) -> Result<(), IdentityError> {
        self.ids.borrow_mut().remove(name, origin, hosts);
        Ok(())
    }
}

fn who(name: &str, cookie: &str) -> Identity {
    let cookies = vec![(cookie.to_owned(), Secret::new(format!("{name}-secret")))];
    Identity::from_session(name, ORIGIN, Vec::new(), cookies, Default::default()).unwrap()
}

fn message(method: &str) -> ReplaySource {
    ReplaySource::Message {
        request: HttpMessage::request(
            format!("{method} /admin/export HTTP/1.1\r\nHost: shop.test\r\nAccept: */*\r\nCookie: theme=dark; session=admin-secret\r\n\r\n")
                .into_bytes(),
        ),
        target: Target::new(Scheme::Https, "shop.test", 443),
        answer: Some(answer("200 OK", "all invoices")),
        cut: false,
        elapsed: None,
        row: None,
        sent: None,
    }
}

fn answer(status: &str, body: &str) -> HttpMessage {
    let n = body.len();
    HttpMessage::response(
        format!("HTTP/1.1 {status}\r\nContent-Length: {n}\r\n\r\n{body}").into_bytes(),
    )
}

struct Rig {
    view: Replay,
    api: Fake,
    asked: Vec<AppRequest>,
}

impl Rig {
    fn new(method: &str) -> Self {
        Self::scoped(method, Scope::default())
    }

    fn scoped(method: &str, scope: Scope) -> Self {
        let mut r = Self {
            view: Replay::default(),
            api: Fake::new(scope),
            asked: Vec::new(),
        };
        r.view.prepare(message(method), false, Some(&r.api));
        r.answer_prepare();
        r
    }

    fn with(&mut self, f: impl FnOnce(&mut Replay, Api, &mut ToolCx)) {
        let mut cx = ToolCx::at(None, Instant::now());
        f(&mut self.view, Some(&self.api), &mut cx);
        self.asked = cx.take_requests();
    }

    fn answer_prepare(&mut self) {
        let n = self.api.prepared();
        self.notice(n);
    }

    fn notice(&mut self, n: ReplayNotice) {
        self.with(|v, api, cx| v.on_notice(&n, api, cx));
    }

    fn act(&mut self, action: Action) {
        self.with(|v, api, cx| {
            v.handle_with(&action, api, cx);
        });
    }

    fn cmd(&mut self, c: ReplayCmd) {
        self.act(Action::Replay(c));
    }

    fn dialog(&self) -> &Dialog {
        let d = self.asked.iter().find_map(|r| match r {
            AppRequest::Confirm(d) => Some(d.as_ref()),
            _ => None,
        });
        d.unwrap_or_else(|| panic!("no question: {:?}", self.asked))
    }

    fn say(&mut self, yes: bool) {
        let id = self.dialog().id;
        self.with(|v, api, cx| v.answered(id, yes, false, api, cx));
    }

    /// Sends the ticked rows and answers them with `answers`.
    fn run(&mut self, answers: &[(&str, &str)]) {
        self.cmd(ReplayCmd::Send);
        self.say(true);
        let request = self.api.next.get();
        for (index, (status, body)) in answers.iter().enumerate() {
            let a = answer(status, body);
            let original = answer("200 OK", "all invoices");
            self.notice(ReplayNotice::Row {
                request,
                row: Box::new(ReplayRow {
                    mentions: Vec::new(),
                    body_len: a.body().len(),
                    too_large: false,
                    index,
                    at: SystemTime::UNIX_EPOCH,
                    compared: Some(compare(Some((&original, false)), &a, false)),
                    answer: Ok(a),
                    elapsed: Duration::from_millis(20 + 7 * index as u64),
                    history: None,
                }),
            });
        }
        self.notice(ReplayNotice::Done { request });
    }

    fn texts(&self, row: usize) -> Vec<String> {
        let cells = self.view.row(row).cells;
        cells.iter().map(|c| c.text.text.to_string()).collect()
    }
}

const ANSWERS: &[(&str, &str)] = &[
    ("200 OK", "all invoices"),
    ("200 OK", "all invoices"),
    ("302 Found", ""),
];

#[test]
fn a_send_names_number_place_and_people_and_waits_for_the_yes() {
    let mut r = Rig::new("DELETE");
    r.cmd(ReplayCmd::Send);
    let d = r.dialog();
    let text = format!("{} {:?}", d.title, d.message);
    for part in [
        "Send 3 requests?",
        "DELETE /admin/export",
        "To https://shop.test",
        "As admin, user and logged out",
        "DELETE can change data: 3 requests will be sent.",
        "Kept from the original: cookie theme",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains("secret"));
    assert!(d.trigger.is_none(), "no key of the view repeats into a yes");
    r.say(false);
    assert!(r.api.sent.borrow().is_empty());
    // A GET says nothing about data.
    let mut r = Rig::new("GET");
    r.cmd(ReplayCmd::Send);
    assert!(!format!("{:?}", r.dialog().message).contains("change data"));
}

#[test]
fn only_the_ticked_rows_go_out_as_they_were_shown() {
    let mut r = Rig::new("GET");
    r.act(Action::Confirm); // no answer yet: unticks admin
    r.cmd(ReplayCmd::Send);
    r.say(true);
    let sent = r.api.sent.borrow();
    let (plan, accepted) = &sent[0];
    assert_eq!(names(plan), "user and logged out");
    assert!(accepted.is_none());
    let first = String::from_utf8_lossy(plan.rows[0].request.as_bytes()).into_owned();
    assert!(first.contains("theme=dark; session=user-secret"), "{first}");
}

#[test]
fn answers_land_on_their_rows_whatever_the_order_on_screen() {
    let mut r = Rig::new("GET");
    r.act(Action::Table(crate::action::TableCmd::SortBy(0)));
    r.act(Action::Table(crate::action::TableCmd::SortBy(0)));
    r.run(ANSWERS);
    assert_eq!(r.texts(1)[4], "same as original");
    assert_eq!(r.texts(2)[1], "200");
    assert_eq!(r.texts(3)[1], "302");
    assert!(
        r.texts(3)[4].starts_with("differs · status, body"),
        "{:?}",
        r.texts(3)
    );
    assert_eq!(r.texts(0)[4], "as recorded");
}

#[test]
fn an_out_of_scope_host_is_asked_about_first_and_an_excluded_one_refused() {
    let elsewhere = Scope {
        include: vec![ScopeRule::host("other.test").unwrap()],
        ..Scope::default()
    };
    let mut r = Rig::scoped("GET", elsewhere);
    r.cmd(ReplayCmd::Send);
    assert!(
        r.dialog().title.to_lowercase().contains("scope"),
        "{:?}",
        r.dialog()
    );
    r.say(true);
    // Saying yes to the host is not yet a yes to the requests.
    assert!(r.api.sent.borrow().is_empty());
    assert_eq!(r.dialog().title, "Send 3 requests?");
    r.say(true);
    let accepted = r.api.sent.borrow()[0].1.clone();
    assert_eq!(accepted.unwrap().host, "shop.test");

    let excluded = Scope {
        exclude: vec![ScopeRule::host("shop.test").unwrap()],
        ..Scope::default()
    };
    let mut r = Rig::scoped("GET", excluded);
    r.cmd(ReplayCmd::Send);
    assert!(!r.asked.iter().any(|q| matches!(q, AppRequest::Confirm(_))));
    assert!(r.api.sent.borrow().is_empty());
}

#[test]
fn a_session_changed_under_the_question_sends_nothing() {
    let mut r = Rig::new("GET");
    r.cmd(ReplayCmd::Send);
    let asked = std::mem::take(&mut r.asked);
    let mut new = who("admin", "session");
    new.cookies[0].1 = Secret::new("fresh-secret");
    r.api.put(new).unwrap();
    r.notice(ReplayNotice::Identities);
    r.answer_prepare();
    r.asked = asked;
    r.say(true);
    assert!(r.api.sent.borrow().is_empty());
}

#[test]
fn a_new_session_drops_that_answer_and_keeps_the_others() {
    let mut r = Rig::new("GET");
    r.run(ANSWERS);
    let mut new = who("user", "session");
    new.cookies[0].1 = Secret::new("fresh-secret");
    r.api.put(new).unwrap();
    r.notice(ReplayNotice::Identities);
    r.answer_prepare();
    assert_eq!(r.texts(1)[4], "same as original");
    assert_eq!(r.texts(2)[1], "", "the user's answer was another session's");
}

#[test]
fn a_stop_leaves_the_rest_unsent() {
    let mut r = Rig::new("GET");
    r.cmd(ReplayCmd::Send);
    r.say(true);
    assert_eq!(r.view.verbs()[0].label, "Stop");
    r.act(Action::Cancel);
    assert!(r.api.stopped.get());
    let request = r.api.next.get();
    r.notice(ReplayNotice::Done { request });
    assert_eq!(r.texts(1)[1], "");
    assert_eq!(r.view.verbs()[0].label, "Send 3…");
}

#[test]
fn compare_takes_the_original_or_the_marked_row() {
    let mut r = Rig::new("GET");
    r.run(ANSWERS);
    let labels = |r: &Rig| {
        r.asked.iter().find_map(|q| match q {
            AppRequest::OpenScry { a, b } => Some((a.label.clone(), b.label.clone())),
            _ => None,
        })
    };
    r.act(Action::ScrollUp);
    r.cmd(ReplayCmd::Compare);
    assert_eq!(labels(&r), None, "the original with itself");
    r.act(Action::ScrollDown);
    r.cmd(ReplayCmd::Compare);
    assert_eq!(labels(&r), Some(("original".into(), "as admin".into())));
    r.cmd(ReplayCmd::Mark);
    r.act(Action::ScrollDown);
    r.cmd(ReplayCmd::Compare);
    assert_eq!(labels(&r), Some(("as admin".into(), "as user".into())));
}

#[test]
fn the_form_proposes_the_session_and_saves_it_for_this_origin_only() {
    let mut r = Rig::new("GET");
    r.cmd(ReplayCmd::New);
    // Without a name nothing is kept.
    r.cmd(ReplayCmd::FormSave);
    assert_eq!(r.api.ids.borrow().list().len(), 2);
    r.type_name("ops");
    r.cmd(ReplayCmd::FormSave);
    assert!(r.view.form.is_none());
    let ids = r.api.ids.borrow();
    let ops = ids.list().iter().find(|i| i.name == "ops").unwrap();
    assert_eq!(ops.origins, [ORIGIN]);
    assert_eq!(ops.cookies.len(), 1, "theme is no session: {ops:?}");
    assert_eq!(ops.cookies[0].1.expose(), "admin-secret");
    assert!(ops.headers.is_empty(), "{ops:?}");
}

#[test]
fn a_request_from_elsewhere_never_disturbs_a_form_or_a_run() {
    let mut r = Rig::new("GET");
    let other = AppRequest::ReplayAs {
        source: Box::new(message("POST")),
        identity: false,
        from: Some("the browser".into()),
    };
    r.cmd(ReplayCmd::New);
    r.with(|v, _, cx| assert!(v.receive(&other, cx)));
    assert!(r.view.form.is_some() && r.view.from.is_none());
    r.act(Action::Cancel);
    r.cmd(ReplayCmd::Send);
    r.say(true);
    r.with(|v, _, cx| assert!(v.receive(&other, cx)));
    assert!(r.view.run.is_some() && r.view.from.is_none());
}

#[test]
fn deleting_an_identity_is_asked_and_logged_out_stays() {
    let mut r = Rig::new("GET");
    r.act(Action::ScrollBottom);
    r.cmd(ReplayCmd::Delete);
    assert!(!r.asked.iter().any(|q| matches!(q, AppRequest::Confirm(_))));
    r.act(Action::ScrollUp);
    r.cmd(ReplayCmd::Delete);
    assert_eq!(r.api.ids.borrow().list().len(), 2);
    r.say(true);
    let ids = r.api.ids.borrow();
    assert_eq!(ids.list().len(), 1);
    assert_eq!(ids.list()[0].name, "admin");
}

// ---- on screen -------------------------------------------------------------------

fn app(view: Replay, w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.install(Box::new(view));
    app.act(Action::SelectTab(ToolId::Replay.tab())).settle();
    app
}

/// The form for a new identity over a request.
pub(crate) fn with_form() -> Replay {
    let mut r = Rig::new("GET");
    r.cmd(ReplayCmd::New);
    r.view
}

/// A replay with its answers.
pub(crate) fn answered() -> Replay {
    let mut r = Rig::new("GET");
    r.run(ANSWERS);
    r.act(Action::ScrollDown);
    r.view
}

#[test]
fn screens() {
    insta::assert_snapshot!(
        "replay_empty_80x24",
        app(Replay::default(), 80, 24).styled()
    );
    insta::assert_snapshot!(
        "replay_ready_80x24",
        app(Rig::new("GET").view, 80, 24).styled()
    );
    insta::assert_snapshot!("replay_answers_80x24", app(answered(), 80, 24).styled());
    insta::assert_snapshot!("replay_answers_200x60", app(answered(), 200, 60).styled());
    insta::assert_snapshot!(
        "replay_answers_80x24_no_color",
        app(answered(), 80, 24).styled_at(Depth::None)
    );
    insta::assert_snapshot!("replay_answers_100x30", app(answered(), 100, 30).styled());
    insta::assert_snapshot!("replay_form_80x24", app(with_form(), 80, 24).styled());
}

#[test]
fn tree_snapshot() {
    let mut view = answered();
    view.form = Some(form::Form::new(
        &view.shown.as_ref().unwrap().request,
        &view.shown.as_ref().unwrap().target,
        &[],
    ));
    let v = crate::dispatch::View::ported(view.tree());
    assert_eq!(v.tree().problems(), []);
    for n in v.tree().preorder() {
        for a in &n.actions {
            assert_eq!(a.agent, hexe_core::tree::AgentExposure::Never, "{n:?}");
        }
    }
    let text = crate::tree::snapshot(v.tree());
    assert!(!text.contains("secret"), "{text}");
    insta::assert_snapshot!("tree__replay__answers-and-form", text);
}

/// Every button by keyboard: `Down` from the last row, `Left` / `Right`, and
/// the one with the keys is marked and never gives way.
#[test]
fn the_keyboard_reaches_every_button() {
    let mut app = app(Rig::new("GET").view, 80, 24);
    // original, admin, user, logged out.
    app.act(Action::ScrollBottom).settle();
    assert!(!app.screen().contains("▸[ Send 3… ]"));
    app.act(Action::ScrollDown).settle();
    app.find_text("▸[ Send 3… ]");
    for (label, width) in [
        ("▸Open in Recast", 80),
        ("▸Compare", 80),
        ("▸New identity…", 80),
        ("▸Show credentials", 60),
    ] {
        app.resize(width, 24);
        app.keys("right").settle();
        app.find_text(label);
    }
    app.keys("enter").settle();
    app.find_text("▸Mask credentials");
    // Up is back on the row the keys came from.
    app.act(Action::ScrollUp).settle();
    app.find_text("▸ [x] logged out");
    assert!(!app.screen().contains("▸Mask"));
}

/// `Enter` on Send asks; nothing goes out before the answer.
#[test]
fn send_by_keyboard_still_asks() {
    let mut r = Rig::new("GET");
    r.act(Action::ScrollBottom);
    r.act(Action::ScrollDown);
    r.act(Action::Confirm);
    let question = format!("{:?}", r.dialog());
    assert!(question.contains("Send 3 requests"), "{question}");
    assert!(r.api.sent.borrow().is_empty());
}

/// `Ctrl+Space` asks from every pane, as Recast casts; pressed again it
/// never answers, whichever question is up (user decision 2026-12-31).
#[test]
fn ctrl_space_asks_and_never_answers() {
    let send = Action::Replay(ReplayCmd::Send);
    let mut app = app(Rig::new("GET").view, 160, 45);
    for pane in 0..4 {
        let chain = app.state.chain();
        let bound = app
            .state
            .keymap
            .lookup(&chain, &"ctrl+space".parse().unwrap());
        assert_eq!(bound, Some(&send), "{pane}: {chain:?}");
        app.act(Action::FocusNext).settle();
    }
    let question = |method: &str| {
        let mut r = Rig::new(method);
        r.cmd(ReplayCmd::Send);
        r.dialog().clone()
    };
    let scope = crate::scope_gate::ask(
        Purpose::Tool(ToolId::Replay),
        "10.0.0.5:443",
        crate::scope_gate::Send::Replay,
    );
    for d in [question("GET"), question("POST"), scope] {
        assert!(d.trigger.is_none() && d.trigger_chords.is_empty(), "{d:?}");
        let title = d.title.clone();
        app.state.overlay = Some(crate::app::Overlay::Dialog(d));
        app.state.dirty = true;
        app.settle();
        for _ in 0..3 {
            app.keys("ctrl+space").settle();
        }
        let up =
            matches!(&app.state.overlay, Some(crate::app::Overlay::Dialog(d)) if d.title == title);
        assert!(up, "{title}: {}", app.screen());
    }
}

/// The palette over the view leads with what the view does, typed or not.
#[test]
fn the_palette_leads_with_the_views_own_actions() {
    let mut app = app(Rig::new("GET").view, 120, 40);
    app.act(Action::CommandPalette).settle();
    app.type_text("send").settle();
    let first = |app: &App| {
        let s = app.screen();
        let row = s.lines().find(|l| l.contains("┃▸")).unwrap_or_default();
        row.to_owned()
    };
    assert!(
        first(&app).contains("Replay as: send the ticked"),
        "{}",
        app.screen()
    );
}

/// The tree's focus gives the view's keys in every state.
#[test]
fn the_chain_is_the_trees() {
    let chain = |r: &Replay| {
        let v = crate::dispatch::View::ported(r.tree());
        assert_eq!(v.tree().problems(), []);
        assert_eq!(v.chain(), r.focus_chain());
    };
    chain(&Replay::default());
    let mut r = Rig::new("GET");
    for pane in [TABLE, VERBS, REQUEST, ANSWER] {
        r.view.panes.set_focus(pane);
        chain(&r.view);
    }
    r.cmd(ReplayCmd::New);
    chain(&r.view);
}

#[test]
fn the_mouse_ticks_sorts_and_opens() {
    let mut app = app(answered(), 120, 40);
    // The tick box of the user's row.
    let (x, y) = app.find_text("[x] user");
    app.click(x + 1, y).settle();
    app.find_text("[ ] user");
    app.find_text("Send 2…");
    // A heading sorts; the original stays on top.
    let (x, y) = app.find_text("Identity");
    app.click(x + 1, y).settle();
    app.click(x + 1, y).settle();
    let row = |app: &App, t: &str| app.find_text(t).1;
    assert!(row(&app, "[ ] user") < row(&app, "[x] admin"));
    assert!(row(&app, "as recorded") < row(&app, "[ ] user"));
    // The verb asks; nothing is sent by a click.
    let (x, y) = app.find_text("Send 2…");
    app.click(x + 1, y).settle();
    // A double click on an answered row opens it in Recast.
    let (x, y) = app.find_text("same as original");
    app.dbl(x + 1, y).settle();
    assert_eq!(app.active(), ToolId::Recast);
}

#[test]
fn a_right_click_offers_the_rows_commands() {
    let mut app = app(answered(), 120, 40);
    let (x, y) = app.find_text("[x] admin");
    app.right_click(x + 5, y).settle();
    for t in ["Open in Recast", "Delete identity…", "Send as this one"] {
        app.find_text(t);
    }
}

/// Names, addresses and answers come from files and targets: they are
/// escaped, and no size breaks the layout.
#[test]
fn hostile_text_and_any_size_draw() {
    for (w, h) in [(60, 16), (80, 24), (99, 20), (100, 30), (160, 45)] {
        let mut r = Rig::new("GET");
        r.api
            .ids
            .borrow_mut()
            .put(who("ÄÖ長い名前長い名前", "session"))
            .unwrap();
        r.view.from = Some("page \u{202e}\x1b[31m evil ".repeat(20));
        r.notice(ReplayNotice::Identities);
        r.answer_prepare();
        r.run(&[("200 \x1b[2J", "\u{202e}\x00\x1b[31m"); 4]);
        r.cmd(ReplayCmd::New);
        let screen = app(r.view, w, h).screen();
        assert!(!screen.contains(['\x1b', '\u{202e}']), "{w}x{h}");
    }
}

/// A `message` with other headers, answer, row and sent bytes.
fn asked(headers: &str, a: HttpMessage, of: Option<HistoryId>, was: Option<&str>) -> ReplaySource {
    let request = |h: &str| {
        HttpMessage::request(format!("GET /admin/export HTTP/1.1\r\n{h}\r\n").into_bytes())
    };
    let ReplaySource::Message { target, .. } = message("GET") else {
        unreachable!()
    };
    ReplaySource::Message {
        request: request(headers),
        target,
        answer: Some(a),
        cut: false,
        elapsed: None,
        row: of,
        sent: was.map(request),
    }
}

impl Rig {
    fn type_name(&mut self, name: &str) {
        for c in name.chars() {
            self.act(Action::Key(crate::keymap::KeyChord::new(
                Mods::NONE,
                Key::Char(c),
            )));
        }
    }

    fn over(source: ReplaySource) -> Self {
        let mut r = Self::new("GET");
        r.ask(source);
        r
    }

    fn ask(&mut self, source: ReplaySource) {
        self.with(|v, api, _| v.prepare(source, false, api));
        self.answer_prepare();
    }
}

const PLAIN: &str = "Host: shop.test\r\nCookie: session=admin-secret\r\n";

/// Two rows with the same bytes: what was compared with one answer says
/// nothing about the other.
#[test]
fn a_verdict_belongs_to_the_row_it_was_compared_with() {
    let row = |n, status| {
        asked(
            PLAIN,
            answer(status, "all invoices"),
            Some(HistoryId(n)),
            None,
        )
    };
    let mut r = Rig::over(row(1, "200 OK"));
    r.run(ANSWERS);
    assert_eq!(r.texts(1)[4], "same as original");
    // The same row again: its results are still true.
    r.ask(row(1, "200 OK"));
    assert_eq!(r.texts(1)[4], "same as original");
    r.ask(row(2, "403 Forbidden"));
    assert_eq!(r.texts(0)[1], "403");
    for n in 1..=3 {
        assert_eq!(r.texts(n)[4], "", "row {n}");
    }
    // Sent again from Recast, without a row: the answer tells.
    r.run(ANSWERS);
    r.ask(asked(
        PLAIN,
        answer("500 Oops", ""),
        Some(HistoryId(2)),
        None,
    ));
    assert_eq!(r.texts(1)[4], "");
}

#[test]
fn an_identity_of_another_host_is_shown_and_never_sent() {
    let headers = "Host: other.test\r\nX-User: alice\r\nCookie: session=admin-secret\r\n";
    let mut r = Rig::over(asked(headers, answer("200 OK", "x"), None, None));
    let texts = r.texts(1);
    assert_eq!(texts[1], "not sent");
    assert_eq!(texts[4], "made for Host shop.test, not other.test");
    r.cmd(ReplayCmd::Toggle);
    r.cmd(ReplayCmd::Send);
    let d = format!("{:?}", r.dialog());
    assert!(d.contains("Send 1 request?"), "{d}");
    // Where it really goes, and what stays in it.
    assert!(d.contains("To https://shop.test · Host other.test"), "{d}");
    assert!(d.contains("Kept from the original: X-User"), "{d}");
    r.say(true);
    let sent = r.api.sent.borrow();
    assert_eq!(names(&sent[0].0), "logged out");
    assert!(!String::from_utf8_lossy(sent[0].0.rows[0].request.as_bytes()).contains("secret"));
}

#[test]
fn an_identity_made_with_a_host_is_for_that_host() {
    let headers = "Host: other.test\r\nCookie: session=ops-secret\r\n";
    let mut r = Rig::over(asked(headers, answer("200 OK", "x"), None, None));
    r.cmd(ReplayCmd::New);
    r.type_name("ops");
    r.cmd(ReplayCmd::FormSave);
    r.notice(ReplayNotice::Identities);
    r.answer_prepare();
    let ids = r.api.ids.borrow().list().to_vec();
    let ops = ids.iter().find(|i| i.name == "ops").unwrap();
    assert_eq!(ops.hosts, ["other.test"]);
    let of = |r: &Rig, name: &str| (1..=4).map(|n| r.texts(n)).find(|t| t[0] == name).unwrap();
    assert_eq!(of(&r, "ops")[1], "");
    assert_eq!(of(&r, "admin")[1], "not sent");
}

/// A Recast tab holds `{{token}}`; an identity's values go out as they are.
#[test]
fn an_identity_takes_the_value_that_was_sent_or_none() {
    let written = "Host: shop.test\r\nAuthorization: Bearer {{token}}\r\n";
    let sent = "Host: shop.test\r\nAuthorization: Bearer real\r\n";
    let ok = || answer("200 OK", "x");
    let mut r = Rig::over(asked(written, ok(), None, Some(sent)));
    r.cmd(ReplayCmd::New);
    r.type_name("ops");
    r.cmd(ReplayCmd::FormSave);
    assert!(r.view.form.is_none());
    let ids = r.api.ids.borrow().list().to_vec();
    let ops = ids.iter().find(|i| i.name == "ops").unwrap();
    assert_eq!(ops.headers[0].1.expose(), "Bearer real");

    let mut r = Rig::over(asked(written, ok(), None, None));
    r.cmd(ReplayCmd::New);
    r.type_name("ops");
    r.cmd(ReplayCmd::FormSave);
    let why = r.view.form.as_ref().unwrap().problem.clone().unwrap();
    assert!(why.contains("holds {{token}}"), "{why}");
    assert_eq!(r.api.ids.borrow().list().len(), 2);
}

#[test]
fn a_body_that_is_not_held_is_not_opened_or_compared() {
    let mut r = Rig::new("GET");
    r.run(ANSWERS);
    let line = r.view.line_mut(1).unwrap();
    let State::Done(row) = &mut line.state else {
        panic!("no answer")
    };
    (row.too_large, row.body_len) = (true, 70_000_000);
    row.mentions = vec!["sets cookie new".to_owned()];
    assert_eq!(r.texts(1)[2], "70000000");
    assert_eq!(r.texts(1)[4], "same as original · sets cookie new");
    for cmd in [ReplayCmd::Open, ReplayCmd::Compare] {
        r.cmd(cmd);
        let opened =
            |q: &AppRequest| matches!(q, AppRequest::OpenExchange(_) | AppRequest::OpenScry { .. });
        assert!(!r.asked.iter().any(opened), "{cmd:?}");
    }
    assert!(r.view.pane_note(ANSWER).contains("Traffic"));
}

/// Every length says `differs`: a bare list could be read as what is equal.
#[test]
fn a_shortened_comparison_still_says_differs() {
    use hexe_core::replay::Difference;
    let all = Difference {
        status: true,
        location: true,
        described: false,
        body: Some(0),
    };
    let text = format!("{:?}", super::compared(Some(Compared::Differs(all)), &[]));
    assert!(text.contains("\"differs · status +2\""), "{text}");
    assert_eq!(text.matches("differs").count(), 4, "{text}");
}

/// A credential in the path is in no title, question or note.
#[test]
fn a_token_in_the_path_is_in_no_text() {
    let line = "Host: shop.test\r\nCookie: sekritletters\r\n";
    let mut source = asked(line, answer("200 OK", "x"), None, None);
    let ReplaySource::Message { request, .. } = &mut source else {
        panic!("no message")
    };
    let path = " /in;jsessionid=sekrit/eyJsekritsekrit/";
    let text = request.to_text_lossy().replacen(" /", path, 1);
    *request = HttpMessage::request(text.into_bytes());
    let mut r = Rig::over(source);
    r.cmd(ReplayCmd::Send);
    let d = format!("{:?}", r.dialog());
    assert!(d.contains("a cookie without a name (13 B)"), "{d}");
    assert!(d.contains("URL jsessionid"), "{d}");
    let title = r
        .view
        .shown
        .as_ref()
        .map(|s| s.title_of(&s.request))
        .unwrap();
    let shown = r.view.request.message().to_text_lossy().into_owned();
    let v = crate::dispatch::View::ported(r.view.tree());
    let tree = crate::tree::snapshot(v.tree());
    let screen = app(r.view, 160, 50).screen();
    for text in [&d, &title, &shown, &screen, &tree] {
        assert!(!text.contains("sekrit"), "{text}");
    }
}

/// What the view holds already counts for the next send.
#[test]
fn rows_sent_one_by_one_share_the_cap() {
    let mut r = Rig::new("GET");
    r.run(ANSWERS);
    let shown = r.view.shown.as_mut().unwrap();
    assert_eq!(shown.ticked().plan.held, 0, "all are sent anew");
    shown.lines[0].ticked = false;
    assert_eq!(shown.ticked().plan.held, "all invoices".len());
}

/// Two tenants on one address, an admin each.
#[test]
fn deleting_one_admin_leaves_the_one_of_the_other_host() {
    let mut r = Rig::new("GET");
    let mut other = who("admin", "session");
    other.hosts = vec!["other.test".to_owned()];
    r.api.put(other).unwrap();
    r.notice(ReplayNotice::Identities);
    r.answer_prepare();
    let refused = |r: &Rig| {
        let lines = &r.view.shown.as_ref().unwrap().lines;
        lines.iter().position(|l| l.planned.refused.is_some())
    };
    let at = refused(&r).unwrap();
    r.view.table.select(at + 1);
    r.cmd(ReplayCmd::Delete);
    let d = format!("{:?}", r.dialog());
    assert!(d.contains("Host other.test"), "{d}");
    r.say(true);
    let left = r.api.ids.borrow().list().to_vec();
    assert!(left.iter().any(|i| i.name == "admin" && i.hosts.is_empty()));
    assert!(left.iter().all(|i| i.hosts.is_empty()));
}

/// At no width does a verdict with a note read as plain "same".
#[test]
fn a_note_is_told_at_every_width() {
    let c = super::compared(Some(Compared::Same), &["another ETag".to_owned()]);
    assert_eq!(c.text.text.to_string(), "same as original · another ETag");
    assert_eq!(c.shorter, ["same as original · 1 note", "same · 1 note"]);
}

#[test]
fn an_answers_cookies_are_masked_until_asked_for() {
    let set = "HTTP/1.1 200 OK\r\nSet-Cookie: session=sekrit; Path=/\r\n\r\nx";
    let set = HttpMessage::response(set.as_bytes().to_vec());
    let mut r = Rig::over(asked(PLAIN, set.clone(), None, None));
    r.act(Action::ScrollUp);
    let text = |r: &Rig| {
        let a = r.view.answer.as_ref().unwrap();
        a.message().to_text_lossy().into_owned()
    };
    r.view.table.select(0);
    r.view.show_row();
    assert!(
        text(&r).contains("session=••• (6 B); Path=/"),
        "{}",
        text(&r)
    );
    r.cmd(ReplayCmd::Reveal);
    assert_eq!(text(&r).as_bytes(), set.as_bytes());
    r.cmd(ReplayCmd::Reveal);
    assert!(!text(&r).contains("sekrit"));
}

/// The list is no promise, and says so where it stands.
#[test]
fn the_kept_list_says_what_it_is() {
    let mut r = Rig::new("GET");
    r.cmd(ReplayCmd::Send);
    assert!(r
        .dialog()
        .message
        .iter()
        .any(|l| l.contains(super::REFERENCE)));
    r.view.table.select(1);
    let screen = app(r.view, 160, 50).screen();
    assert!(screen.contains("HEXE lists what it recognises"), "{screen}");
}
