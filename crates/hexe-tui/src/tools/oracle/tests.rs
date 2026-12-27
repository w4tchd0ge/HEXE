//! Oracle client tests: state against a fake engine, the server's state on
//! the context line, and the app-level flows (copy, insert, indicator, hit
//! toasts, dialogs). What came back is the Signals view's
//! ([`crate::tools::signals`]).

use std::cell::{Cell, RefCell};
use std::net::IpAddr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hexe_core::oast::{
    HttpProtocol, Interaction, InteractionId, InteractionKind, InteractionSummary, OastError,
    OastSeq, Payload, PayloadId, PollReport, ServerLocation,
};

use super::*;
use crate::action::Action;
use crate::engine::EngineNotice;
use crate::testkit::{assert_screen, App};
use crate::tools::signals::Signals;

/// 2026-10-31 00:00:00 UTC.
const DAY0: u64 = 1_793_404_800;

fn at(h: u64, m: u64, s: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(DAY0 + h * 3600 + m * 60 + s)
}

const PREFIX: &str = "c58bduhe008dovpvhvug";

fn pid(n: u32) -> PayloadId {
    PayloadId::parse(&format!("{PREFIX}mz6kfa5g{n:05}")).unwrap_or_else(|e| panic!("{e}"))
}

fn payload(n: u32, custom: Option<&str>) -> Payload {
    Payload::new(pid(n), custom, Some(ServerLocation::new("oast.fun")))
        .unwrap_or_else(|e| panic!("{e}"))
        .with_placement(hexe_core::oast::CustomDataPlacement::Subdomain)
}

/// Every call the tool made.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Call {
    Generate(Option<String>, Option<String>),
    Poll,
    Note(PayloadId, Option<String>),
    Consent(u64, OastAnswer),
    AskAgain,
    Reset,
}

/// A scripted engine: ids count up, payloads come from `pid`.
#[derive(Default)]
struct Fake {
    made: Cell<u32>,
    calls: RefCell<Vec<Call>>,
    refuse: Cell<Option<bool>>,
}

impl Fake {
    fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }

    fn last(&self, want: impl Fn(&Call) -> bool) -> Option<Call> {
        self.calls.borrow().iter().rev().find(|c| want(c)).cloned()
    }

    fn clear(&self) {
        self.calls.borrow_mut().clear();
    }
}

impl OracleApi for Fake {
    fn generate(&self, custom: Option<&str>, note: Option<String>) -> Result<Payload, OastError> {
        self.calls
            .borrow_mut()
            .push(Call::Generate(custom.map(str::to_owned), note));
        match self.refuse.get() {
            Some(true) => return Err(OastError::Disabled),
            Some(false) => return Err(OastError::Unreachable("no client".into())),
            None => {}
        }
        self.made.set(self.made.get() + 1);
        Ok(payload(90 + self.made.get(), custom))
    }
    fn poll_now(&self) {
        self.calls.borrow_mut().push(Call::Poll);
    }
    fn set_note(&self, id: PayloadId, note: Option<String>) {
        self.calls.borrow_mut().push(Call::Note(id, note));
    }
    fn consent(&self, id: u64, answer: OastAnswer) {
        self.calls.borrow_mut().push(Call::Consent(id, answer));
    }
    fn ask_again(&self) {
        self.calls.borrow_mut().push(Call::AskAgain);
    }
    fn reset_client(&self) {
        self.calls.borrow_mut().push(Call::Reset);
    }
}

/// The number of the questions these tests ask.
const QUESTION: u64 = 7;

/// The privacy notice for `server`.
fn asks_server(server: &str) -> EngineNotice {
    asks(OastAsk::Server {
        server: server.into(),
    })
}

fn asks(ask: OastAsk) -> EngineNotice {
    EngineNotice::OastConsent { id: QUESTION, ask }
}

fn setup() -> Setup {
    Setup {
        configured: true,
        server_url: "https://oast.fun".into(),
        server: "oast.fun".into(),
        poll_secs: 5,
        plain_http: false,
        no_cert_check: false,
    }
}

/// A tool with health `Ok`, a fixed clock and the last poll at 22:23:32.
fn ready() -> Oracle {
    let mut t = Oracle::with_setup(setup());
    t.health = OastHealth::Ok;
    t.last_ok = Some(at(22, 23, 32));
    t
}

fn cx() -> ToolCx {
    ToolCx::new(None)
}

/// Toasts, with a copy shown as the app toasts it (`Copied <what>`).
fn toasts(cx: &mut ToolCx) -> Vec<String> {
    cx.take_requests()
        .into_iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) | AppRequest::ToastWithKeys(t, _) => Some(t),
            AppRequest::Copy { what, .. } => Some(format!("Copied {what}")),
            _ => None,
        })
        .collect()
}

/// The view over client `t`.
fn view(t: Oracle) -> Box<Signals> {
    let mut s = Signals::default();
    s.oracle = t;
    Box::new(s)
}

/// The view over `t` in an app at `w`x`h`, Signals active.
fn app(t: Oracle, w: u16, h: u16) -> App {
    let mut a = App::sized(w, h);
    a.state.oast = t.health.clone();
    a.install(view(t));
    a.state.active = ToolId::Oast.tab();
    a.state.dirty = true;
    a.settle();
    a.state.dirty = true;
    a.settle();
    a
}

/// HTTP hit `seq`.
fn hit(seq: i64) -> InteractionSummary {
    InteractionSummary {
        no_server_time: false,
        seq: OastSeq(seq),
        id: InteractionId::new(format!("i{seq}")),
        kind: InteractionKind::Http,
        payload_id: pid(1),
        custom_data: None,
        client_ip: IpAddr::from([203, 0, 113, 7]),
        client_port: 51544,
        server_at: at(22, 23, 32),
        received_at: at(22, 23, 32),
        server: Some(ServerLocation::new("oast.fun")),
        detail: "GET /x HTTP/1.1".to_owned(),
    }
}

/// §4.2 R2: the target comes from the record's server, else the
/// configured URL (host and port, never the header's display text); a
/// self-hosted server's own port is kept for its scheme.
#[test]
fn recast_target_is_the_real_server() {
    use hexe_core::net::Scheme;
    let mut t = ready();
    t.setup.server_url = "http://Oracle.Internal:8080/".into();
    t.setup.server = "oracle.inte…".into(); // display text, never used
    let mut i = Interaction {
        no_server_time: false,
        id: InteractionId::new("i1"),
        kind: InteractionKind::Http,
        at: at(22, 23, 32),
        client_ip: IpAddr::from([203, 0, 113, 7]),
        client_port: 51544,
        dns: None,
        http: None,
        smtp: None,
        payload_id: pid(1),
        custom_data: None,
        server: None,
        provider: None,
    };
    i.server = Some(ServerLocation::new("oracle.internal"));
    let to = t.callback_target(&i, HttpProtocol::Http);
    assert_eq!(
        to.map(|t| (t.scheme, t.host, t.port)),
        Some((Scheme::Http, "oracle.internal".to_owned(), 8080))
    );
    // HTTPS to the same host: that scheme's default port.
    let to = t.callback_target(&i, HttpProtocol::Https);
    assert_eq!(to.map(|t| t.port), Some(443));
    // Another server name in the record: protocol default.
    i.server = Some(ServerLocation::new("oast.fun"));
    let to = t.callback_target(&i, HttpProtocol::Http);
    assert_eq!(to.map(|t| (t.host, t.port)), Some(("oast.fun".into(), 80)));
    // No server in the record: the configured URL.
    i.server = None;
    let to = t.callback_target(&i, HttpProtocol::Http);
    assert_eq!(
        to.map(|t| (t.host, t.port)),
        Some(("oracle.internal".into(), 8080))
    );
    t.setup.server_url = String::new();
    assert_eq!(t.callback_target(&i, HttpProtocol::Http), None);
}

#[test]
fn copy_makes_a_new_noted_payload() {
    let fake = Fake::default();
    let mut t = ready();
    let mut c = cx();
    t.copy_new(None, false, text::COPIED, None, Some(&fake), &mut c);
    let reqs = c.take_requests();
    let copied = reqs.iter().find_map(|r| match r {
        AppRequest::Copy { text, .. } => Some(text.clone()),
        _ => None,
    });
    let want = payload(91, None).to_string();
    assert_eq!(copied.as_deref(), Some(want.as_str()));
    assert!(reqs
        .iter()
        .any(|r| matches!(r, AppRequest::Copy { what, .. } if *what == text::COPIED)));
    assert_eq!(fake.calls()[0], Call::Generate(None, Some("Copied".into())));
    t.copy_new(None, true, text::COPIED_URL, None, Some(&fake), &mut c);
    assert!(fake
        .calls()
        .contains(&Call::Generate(None, Some("Copied as URL".into()))));
    assert_eq!(toasts(&mut c), [format!("Copied {}", text::COPIED_URL)]);
    // No client yet / off: nothing copied, says why.
    fake.refuse.set(Some(false));
    t.copy_new(None, false, text::COPIED, None, Some(&fake), &mut c);
    assert_eq!(toasts(&mut c), [text::NOT_READY_COPY]);
    fake.refuse.set(Some(true));
    t.copy_new(None, false, text::COPIED, None, Some(&fake), &mut c);
    assert_eq!(toasts(&mut c), [crate::engine::OAST_OFF]);
}

#[test]
fn poll_now_reports_its_outcome_once() {
    let fake = Fake::default();
    let mut t = ready();
    let mut c = cx();
    t.poll_now(Some(&fake), &mut c);
    t.poll_now(Some(&fake), &mut c);
    assert_eq!(fake.calls(), [Call::Poll], "one poll in flight");
    assert!(t.polling);
    let report = |ok: bool, new: usize, requested: bool| {
        EngineNotice::OastPolled(PollReport {
            at: at(22, 24, 0),
            ok,
            last_ok: Some(at(22, 24, 0)),
            next: at(22, 24, 5),
            new,
            requested,
            error: (!ok).then(|| "refused".to_owned()),
        })
    };
    t.notice(&report(true, 0, false), &mut c);
    assert!(toasts(&mut c).is_empty(), "a scheduled poll is silent");
    t.notice(&report(true, 0, true), &mut c);
    assert_eq!(toasts(&mut c), [text::POLLED_NONE]);
    assert_eq!(t.last_ok, Some(at(22, 24, 0)));
    t.poll_now(Some(&fake), &mut c);
    t.notice(&report(false, 0, true), &mut c);
    assert_eq!(toasts(&mut c), [text::POLL_FAILED]);
    t.poll_now(Some(&fake), &mut c);
    t.notice(&report(true, 3, true), &mut c);
    assert!(toasts(&mut c).is_empty(), "hits need no toast here");
}

#[test]
fn the_privacy_notice_gates_registration() {
    let fake = Fake::default();
    let mut t = Oracle::with_setup(setup());
    let mut c = cx();
    t.notice(&asks_server("https://oast.fun"), &mut c);
    let dialog = match c.take_requests().as_slice() {
        [AppRequest::ConfirmWhenFree(d)] => (**d).clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(dialog.title, "Turn on Oracle?");
    // R1: Keep it off is the default, no letters, a 1 s grace.
    assert_eq!(dialog.selected, crate::dialog::Button::Cancel);
    assert!(!dialog.accelerators);
    assert_eq!(dialog.grace, CONSENT_GRACE);
    assert_eq!(dialog.keys, "Tab, Enter turns it on · Esc keeps it off");
    assert!(dialog.message[0].contains("(public interactsh server)"));
    assert!(dialog.message[1].contains("Self-host for sensitive engagements."));
    t.answer(dialog.id, true, Some(&fake));
    assert_eq!(fake.calls(), [Call::Consent(QUESTION, OastAnswer::Yes)]);
    // Declining keeps it off for the session.
    let mut t = Oracle::with_setup(setup());
    t.notice(&asks_server("https://oracle.internal"), &mut c);
    t.answer(when_free(&mut c).id, false, Some(&fake));
    t.notice(&EngineNotice::OastStatus(OastHealth::Off), &mut c);
    assert!(t.declined && t.is_off());
    assert_eq!(
        fake.last(|_| true),
        Some(Call::Consent(QUESTION, OastAnswer::No))
    );
    let own = Oracle::consent_dialog("https://oracle.internal");
    assert!(own.message[0].contains("(your server)"));
    assert!(own.message[1].starts_with("The server's operator sees every hit"));
    assert!(own.message[1].contains("SMTP sessions. Test only systems"));
    assert!(!own.message[1].contains("Self-host"), "already self-hosted");
}

/// A plugin provider's notice names the plugin and every granted host in
/// full, counted, never cut (QA-3010).
#[test]
fn a_provider_notice_names_the_plugin_and_its_hosts_whole() {
    let hosts = ["127.0.0.1".to_owned(), "oast.example.org".to_owned()];
    let d = Oracle::provider_dialog("example.line-oast", &hosts, &[]);
    assert_eq!(
        d.message[0],
        "Server: ◇ example.line-oast · 2 hosts: 127.0.0.1, oast.example.org"
    );
    assert!(d.message[1].starts_with("The server's operator sees every hit"));
    assert!(!d.message[1].contains("Self-host"));
}

/// QA-3017: the question about a host granted later names it first and
/// whole, however long the list, and keeps the safe default.
#[test]
fn a_new_host_notice_names_the_new_host_whole() {
    let long = format!("{}.example", vec!["a".repeat(60); 3].join("."));
    let hosts = vec!["127.0.0.1".to_owned(), "b.example".into(), long.clone()];
    let mut a = app(Oracle::with_setup(setup()), 80, 24);
    a.notice(asks(OastAsk::Provider {
        plugin: "example.line-oast".into(),
        hosts: hosts.clone(),
        new_hosts: vec!["b.example".into()],
    }));
    assert!(
        a.screen().contains("Let Oracle use a new host?"),
        "{}",
        a.screen()
    );
    assert_dialog_uncut(&a, "New host (1 of 3): b.example");
    let new = ["b.example".to_owned(), long.clone()];
    let d = Oracle::provider_dialog("example.line-oast", &hosts, &new);
    assert_eq!(
        d.message[0],
        format!("New hosts (2 of 3): b.example, {long}")
    );
    assert_eq!(
        d.message[2],
        "Server: ◇ example.line-oast · agreed before: 127.0.0.1"
    );
    assert_eq!(d.selected, crate::dialog::Button::Cancel);
    assert!(!d.accelerators && d.grace == CONSENT_GRACE);
}

/// Review of QA-3017: with more host names than fit 80x24 the notice says
/// how many there are, scrolls, and takes no yes before every one of them
/// was on screen.
#[test]
fn a_notice_with_many_long_hosts_is_read_to_the_end_before_a_yes() {
    let host = |c: char| {
        let label = c.to_string().repeat(60);
        format!("{label}.{label}.{label}.{label}.example")
    };
    let hosts: Vec<String> = ('a'..='h').map(host).collect();
    let mut a = app(Oracle::with_setup(setup()), 80, 24);
    a.notice(asks(OastAsk::Provider {
        plugin: "example.line-oast".into(),
        hosts: hosts.clone(),
        new_hosts: Vec::new(),
    }));
    a.tick(1000);
    let mut seen = a.screen();
    assert!(seen.contains("8 hosts:"), "{}", a.screen());
    assert!(!seen.contains("hhhh"), "{}", a.screen());
    assert!(
        seen.contains("read to the end to say yes"),
        "{}",
        a.screen()
    );
    assert!(seen.contains("[ Turn on ]"), "{}", a.screen());
    assert_screen!(a, "oracle_consent_many_hosts");
    // Tab, Enter is a yes; it reads on instead until the end was shown.
    a.keys("tab");
    let mut presses = 0;
    while a.screen().contains("read to the end to say yes") {
        a.keys("enter");
        assert!(a.state.overlay.is_some(), "answered unread");
        seen.push_str(&a.screen());
        presses += 1;
        assert!(presses < 20, "{}", a.screen());
    }
    assert!(presses > 0);
    for c in 'a'..='h' {
        assert!(seen.contains(&c.to_string().repeat(50)), "{c} not shown");
    }
    assert!(seen.contains("SMTP"), "{seen}");
    a.keys("enter");
    assert!(a.state.overlay.is_none(), "{}", a.screen());
}

/// QA-3105: a client that came with the project: off, which loses
/// nothing, is the default; the text says what each choice does to placed
/// payloads, and the old one takes a second yes that no letter gives.
#[test]
fn a_projects_own_identity_is_asked_about_before_it_is_used() {
    let fake = Fake::default();
    let mut a = app(Oracle::with_setup(setup()), 80, 24);
    a.notice(asks(OastAsk::Identity));
    assert_screen!(a, "oracle_identity");
    let body = dialog_body(&a);
    for b in [
        "[ New identity ]",
        "[ Old identity… ]",
        "[ Keep it off ]",
        "Old identity: they keep reporting",
        "New identity: they stop reporting",
        "Keep it off: nothing changes",
    ] {
        assert!(body.contains(b), "{b}:\n{}", a.screen());
    }

    let mut t = Oracle::with_setup(setup());
    let mut c = cx();
    let mut open = |t: &mut Oracle| {
        t.notice(&asks(OastAsk::Identity), &mut c);
        when_free(&mut c)
    };
    let d = open(&mut t);
    assert_eq!(d.selected, crate::dialog::Button::Cancel);
    assert!(!d.accelerators && d.grace == CONSENT_GRACE);
    assert!(t.answer(d.id, true, Some(&fake)).is_none());
    let d = open(&mut t);
    assert!(t.answer(d.id, false, Some(&fake)).is_none());
    // The old one: asked again, defaults to going back, which it does.
    let d = open(&mut t);
    let sure = t.answer_extra(d.id).unwrap_or_else(|| panic!("no dialog"));
    assert_eq!(sure.selected, crate::dialog::Button::Cancel);
    assert!(!sure.accelerators && sure.extras.is_empty());
    let back = t
        .answer(sure.id, false, Some(&fake))
        .unwrap_or_else(|| panic!("no way back"));
    assert_eq!(back.title, d.title);
    let sure = t
        .answer_extra(back.id)
        .unwrap_or_else(|| panic!("no dialog"));
    assert!(t.answer(sure.id, true, Some(&fake)).is_none());
    assert_eq!(
        fake.calls(),
        [OastAnswer::Yes, OastAnswer::No, OastAnswer::KeepIdentity]
            .map(|answer| Call::Consent(QUESTION, answer))
    );
}

/// After a no every Oracle action says so, and the question can be asked
/// again. (The view's side: `crate::tools::signals`.)
#[test]
fn the_off_view_after_a_no_says_why_and_asks_again() {
    let fake = Fake::default();
    let mut t = Oracle::with_setup(setup());
    let mut c = cx();
    t.notice(&asks(OastAsk::Identity), &mut c);
    t.answer(when_free(&mut c).id, false, None);
    t.notice(&EngineNotice::OastStatus(OastHealth::Off), &mut c);
    assert_eq!(t.last_ask, Some(OastAsk::Identity));
    t.poll_now(Some(&fake), &mut c);
    t.new_client(&mut c);
    t.copy_new(None, false, text::COPIED, None, Some(&fake), &mut c);
    assert_eq!(toasts(&mut c), [text::KEPT_OFF; 3]);
    assert!(fake.calls().is_empty());
    t.ask_again(Some(&fake), &mut c);
    assert_eq!(fake.calls(), [Call::AskAgain]);
    // Off by configuration has nothing to ask.
    let mut t = Oracle::with_setup(setup());
    t.health = OastHealth::Off;
    t.ask_again(Some(&fake), &mut c);
    assert_eq!(fake.calls().len(), 1);
    assert_eq!(toasts(&mut c), [crate::engine::OAST_OFF]);
    // Oracle came back by itself: nothing to answer.
    t.declined = true;
    t.notice(&EngineNotice::OastStatus(OastHealth::Ok), &mut c);
    assert!(!t.declined);
    t.ask_again(Some(&fake), &mut c);
    assert_eq!(toasts(&mut c), [text::NOTHING_TO_ASK]);
}

/// A newer question replaces an open one: the answer to the old dialog
/// reaches nothing, and the answer to the new one carries its number.
#[test]
fn a_newer_question_replaces_the_open_one() {
    let fake = Fake::default();
    let mut t = Oracle::with_setup(setup());
    let mut c = cx();
    t.notice(&asks_server("https://oast.fun"), &mut c);
    let old = when_free(&mut c);
    let newer = EngineNotice::OastConsent {
        id: QUESTION + 1,
        ask: OastAsk::Provider {
            plugin: "example.line-oast".into(),
            hosts: vec!["b.example".into()],
            new_hosts: Vec::new(),
        },
    };
    t.notice(&newer, &mut c);
    let new = when_free(&mut c);
    t.answer(old.id, true, Some(&fake));
    assert!(fake.calls().is_empty(), "{:?}", fake.calls());
    t.answer(new.id, true, Some(&fake));
    assert_eq!(fake.calls(), [Call::Consent(QUESTION + 1, OastAnswer::Yes)]);
}

/// The one `ConfirmWhenFree` dialog `c` holds (and nothing else).
fn when_free(c: &mut ToolCx) -> crate::dialog::Dialog {
    match c.take_requests().as_slice() {
        [AppRequest::ConfirmWhenFree(d)] => (**d).clone(),
        other => panic!("{other:?}"),
    }
}

/// Starting a new client is irreversible (old payloads stop reporting), so
/// it is answered like the privacy notice: Cancel is the default, no
/// letter and not the action's own chord confirm, and a 1 s grace.
#[test]
fn start_new_client_is_destructive_and_defaults_to_cancel() {
    let fake = Fake::default();
    let mut t = ready();
    let mut c = cx();
    t.new_client(&mut c);
    let d = when_free(&mut c);
    assert!(d.destructive);
    assert_eq!(d.selected, crate::dialog::Button::Cancel);
    assert_eq!(d.keys, "Tab, Enter starts it · Esc keeps the current one");
    assert_eq!(d.trigger, None, "the action's chord must not confirm");
    assert!(!d.accelerators, "no y/n");
    assert_eq!(d.grace, CONSENT_GRACE);
    let mut copy = d.clone();
    for chord in crate::testkit::keys::parse_script("y shift+y n") {
        assert_eq!(
            copy.handle(&Action::Key(chord)),
            crate::dialog::Outcome::Open
        );
    }
    assert_eq!(
        copy.handle(&Action::OastNewClient),
        crate::dialog::Outcome::Open
    );
    assert_eq!(
        copy.handle(&Action::Confirm),
        crate::dialog::Outcome::Cancelled,
        "Enter keeps the current client"
    );
    // A second request while it is open or queued asks nothing more.
    t.new_client(&mut c);
    assert!(c.take_requests().is_empty());
    t.answer(d.id, false, Some(&fake));
    assert!(fake.calls().is_empty());
    t.new_client(&mut c);
    let id = when_free(&mut c).id;
    // The first dialog's id answers nothing any more.
    t.answer(d.id, true, Some(&fake));
    assert!(fake.calls().is_empty());
    t.answer(id, true, Some(&fake));
    assert_eq!(fake.calls(), [Call::Reset]);
    // QA-27: an unusable saved client asks too (old payloads stop
    // reporting either way); nothing resets before the answer.
    fake.clear();
    c.take_requests();
    t.health = OastHealth::Stopped {
        reason: "saved client mismatch".into(),
        new_client: true,
    };
    t.new_client(&mut c);
    let d = match c.take_requests().as_slice() {
        [AppRequest::ConfirmWhenFree(d)] => (**d).clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(d.selected, crate::dialog::Button::Cancel);
    assert!(d.message[0].contains("saved client"), "{:?}", d.message);
    assert!(fake.calls().is_empty(), "not before the answer");
    t.answer(d.id, true, Some(&fake));
    assert_eq!(fake.calls(), [Call::Reset]);
}

/// QA-27 in the app: the header button and the palette action open the
/// destructive dialog; Enter keeps the client.
#[test]
fn qa_new_client_button_and_palette_confirm_first() {
    let stopped = OastHealth::Stopped {
        reason: "saved client mismatch".into(),
        new_client: true,
    };
    let mut t = ready();
    t.health = stopped.clone();
    let mut a = app(t, 120, 40);
    a.state.oast = stopped;
    a.state.dirty = true;
    a.settle();
    let (x, y) = a.find_text("[ Start new client ]");
    a.click(x + 2, y);
    let is_dialog = |a: &App| {
        matches!(&a.state.overlay, Some(crate::app::Overlay::Dialog(d))
            if d.title == "Start a new Oracle client?")
    };
    assert!(is_dialog(&a), "{}", a.screen());
    assert!(
        a.screen()
            .contains("Tab, Enter starts it · Esc keeps the current one"),
        "{}",
        a.screen()
    );
    // (The click moved the clock past the grace.)
    a.keys("y");
    assert!(is_dialog(&a), "no letter answers it");
    a.keys("enter");
    assert!(a.state.overlay.is_none(), "Enter cancels");
    a.act(Action::OastNewClient);
    assert!(is_dialog(&a));
    // Inside the grace everything is swallowed but Esc, the safe answer
    // (QA-37): it always cancels.
    a.keys("y enter");
    assert!(is_dialog(&a), "swallowed: {}", a.screen());
    a.keys("esc");
    assert!(a.state.overlay.is_none(), "{}", a.screen());
}

/// QA K5/K7: answers go to the dialog they belong to. A privacy notice
/// queued behind an open New-client dialog does not take its answer (a
/// "starts it" must never record a consent), and a repeated notice opens
/// one dialog, not two.
#[test]
fn qa_queued_dialogs_get_their_own_answers() {
    let fake = Fake::default();
    let mut t = ready();
    let mut c = cx();
    t.new_client(&mut c);
    let consent = asks_server("https://oast.fun");
    t.notice(&consent, &mut c);
    t.notice(&consent, &mut c);
    let reqs = c.take_requests();
    let ids: Vec<crate::dialog::DialogId> = reqs
        .iter()
        .map(|r| match r {
            AppRequest::ConfirmWhenFree(d) => d.id,
            other => panic!("{other:?}"),
        })
        .collect();
    let [new_client, notice] = ids.as_slice() else {
        panic!("one notice, not two: {reqs:?}");
    };
    // Answered out of turn: each answer still reaches its own question.
    t.answer(*notice, false, Some(&fake));
    assert_eq!(fake.calls(), [Call::Consent(QUESTION, OastAnswer::No)]);
    t.answer(*new_client, true, Some(&fake));
    assert_eq!(
        fake.calls(),
        [Call::Consent(QUESTION, OastAnswer::No), Call::Reset]
    );
    t.answer(*notice, true, Some(&fake));
    assert_eq!(fake.calls().len(), 2, "answered once only");
}

/// QA K5: in the app, a notice that arrives while an overlay is open waits
/// for it; several queue in order, each opening once the previous closes;
/// none is lost or shown twice.
#[test]
fn qa_deferred_dialogs_open_in_turn_after_the_overlay() {
    let mut a = App::sized(80, 24);
    a.state.oast = OastHealth::Starting;
    a.install(view(Oracle::with_setup(setup())));
    a.keys("ctrl+shift+p");
    assert!(matches!(
        a.state.overlay,
        Some(crate::app::Overlay::Palette(_))
    ));
    let d = |title: &str| {
        let mut d = Oracle::consent_dialog("https://oast.fun");
        d.title = title.to_owned();
        d
    };
    a.request(AppRequest::ConfirmWhenFree(Box::new(d("first"))));
    a.request(AppRequest::ConfirmWhenFree(Box::new(d("second"))));
    assert!(matches!(
        a.state.overlay,
        Some(crate::app::Overlay::Palette(_))
    ));
    let title = |a: &App| match &a.state.overlay {
        Some(crate::app::Overlay::Dialog(d)) => d.title.clone(),
        other => format!("{other:?}"),
    };
    a.keys("esc");
    assert_eq!(title(&a), "first");
    // A deferred notice's grace starts when it opens: Enter right after
    // the Esc that closed the overlay before it does not answer it. Esc
    // does, with the safe answer, inside the grace too (QA-37).
    a.keys("enter tab enter");
    assert_eq!(title(&a), "first", "swallowed inside the grace");
    a.keys("esc");
    assert_eq!(title(&a), "second");
    a.tick(1000);
    a.keys("esc");
    assert!(a.state.overlay.is_none());
    assert!(a.state.deferred.is_empty());
}

#[test]
fn hit_toasts_coalesce_and_go_quiet_for_a_minute() {
    let mut h = HitToasts::default();
    let t0 = Instant::now();
    assert_eq!(h.hit(t0, false, 1), Some((1, true)));
    h.shown(text::hits_toast(1));
    assert!(h.is_showing(&text::hits_toast(1)));
    assert_eq!(
        h.hit(t0 + Duration::from_secs(1), true, 1),
        Some((2, false))
    );
    // Expired (not showing): quiet until 60 s after it.
    assert_eq!(h.hit(t0 + Duration::from_secs(10), false, 1), None);
    assert_eq!(h.hit(t0 + Duration::from_secs(63), false, 1), None);
    assert_eq!(
        h.hit(t0 + Duration::from_secs(65), false, 1),
        Some((1, true))
    );
}

#[test]
fn startup_warnings_name_each_insecure_setting() {
    let mut s = setup();
    assert_eq!(s.warning(), None);
    s.plain_http = true;
    assert_eq!(s.warning().map(|w| w.0), Some(text::INSECURE_HTTP));
    s.no_cert_check = true;
    let (toast, log) = s.warning().unwrap_or_default();
    assert_eq!(toast, text::INSECURE_BOTH);
    assert_eq!(log, [text::LOG_PLAIN_HTTP, text::LOG_NO_CERT_CHECK]);
    s.plain_http = false;
    assert_eq!(s.warning().map(|w| w.0), Some(text::INSECURE_TLS));
    let cfg = OracleConfig {
        backend: crate::config::OracleSel::Builtin(crate::config::OracleBackend::Interactsh),
        server_url: Some("http://oracle.example:8080".into()),
        accept_invalid_certs: true,
        ..OracleConfig::default()
    };
    let s = Setup::from_config(&cfg);
    assert!(s.plain_http && s.no_cert_check);
    assert_eq!(s.server, "oracle.example:8080");
}

#[test]
fn snapshot_status_bar_indicator_and_hit_toast() {
    for (w, h) in [(80, 24), (60, 16)] {
        let mut a = App::sized(w, h);
        a.state.oast = OastHealth::Ok;
        a.state.oast_away = None;
        for seq in 1..=3 {
            a.notice(EngineNotice::OastInteraction(Box::new(hit(seq))));
        }
        assert_eq!(a.state.oast_unseen, 3);
        assert_eq!(a.toast(), "3 Oracle hits · Alt+Shift+C shows it");
        assert_screen!(a, "oracle_hit_toast");
        a.state.toast = None;
        a.state.dirty = true;
        a.settle();
        assert_screen!(a, "oracle_indicator");
        let (x, y) = a.find_text("OAST");
        a.click(x, y);
        assert_eq!(a.active(), ToolId::Oast);
        assert_eq!(a.state.oast_unseen, 0);
    }
}

#[test]
fn snapshot_privacy_dialogs_and_plain_http_marker() {
    let mut a = app(Oracle::with_setup(setup()), 80, 24);
    a.notice(asks_server("https://oast.fun"));
    assert_screen!(a, "oracle_consent_public");
    // The lens status line names the lens, then the dialog.
    assert!(a.screen().contains("Signals › Turn on Oracle?"));
    assert_dialog_uncut(&a, "Self-host for sensitive engagements.");
    let mut own = setup();
    own.server_url = "http://oracle.example:8080".into();
    own.server = "oracle.example:8080".into();
    own.plain_http = true;
    let mut t = ready();
    t.setup = own;
    let mut a = app(t, 80, 24);
    // The context line keeps the marker (QA-2758).
    assert!(a.screen().contains("! plain http"), "{}", a.screen());
    assert_screen!(a, "oracle_plain_http");
    a.notice(asks_server("http://oracle.example:8080"));
    assert_screen!(a, "oracle_consent_own");
    assert_dialog_uncut(&a, "The server's operator sees every hit");
    assert!(!dialog_body(&a).contains("Self-host"), "{}", a.screen());
    // Narrow terminals wrap to more rows; still nothing is cut.
    for (w, h) in [(60, 24), (200, 60)] {
        a.resize(w, h);
        assert_dialog_uncut(&a, "authorised to test.");
    }
}

/// The text inside the dialog's thick border, one line per row.
fn dialog_body(a: &App) -> String {
    a.screen()
        .lines()
        .filter_map(|l| {
            let first = l.find('┃')?;
            let last = l.rfind('┃')?;
            (last > first).then(|| l.get(first + '┃'.len_utf8()..last).unwrap_or_default())
        })
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n")
}

/// QA-26: the privacy dialog's body is word-wrapped, left-aligned (two
/// cells of padding) and never cut with `…`; `tail` is on screen.
fn assert_dialog_uncut(a: &App, tail: &str) {
    let body = dialog_body(a);
    assert!(!body.contains('…'), "cut:\n{}", a.screen());
    let joined = body.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(joined.contains(tail), "{tail:?} missing:\n{}", a.screen());
    assert!(
        joined.contains("full HTTP requests and SMTP sessions."),
        "{}",
        a.screen()
    );
    let row = a
        .screen()
        .lines()
        .find(|l| l.contains("Server: "))
        .map(str::to_owned)
        .unwrap_or_default();
    let border = row.find('┃').unwrap_or(0);
    let text = row.find("Server: ").unwrap_or(0);
    assert_eq!(
        row.get(border..text).map(|s| s.chars().count()),
        Some(3),
        "left-aligned with 2-cell padding: {row:?}"
    );
}

/// QA-30: the insecure-config markers stay (shortened) at 80 columns and
/// below, after the server name is gone.
#[test]
fn qa_insecure_markers_survive_narrow_headers() {
    let mut t = ready();
    t.setup.server_url = "http://oast.invalid:9".into();
    t.setup.server = "oast.invalid:9".into();
    t.setup.plain_http = true;
    t.setup.no_cert_check = true;
    t.health = OastHealth::Unreachable {
        since: at(15, 31, 18),
        error: "refused".into(),
        client: true,
    };
    let mut a = app(t, 200, 60);
    assert!(
        a.screen().contains("! plain http ! no cert check"),
        "{}",
        a.screen()
    );
    for (w, h) in [(80, 24), (60, 16)] {
        a.resize(w, h);
        a.settle();
        let header = a
            .screen()
            .lines()
            .find(|l| l.contains("unreachable"))
            .map(str::to_owned)
            .unwrap_or_default();
        // ST0 (U4): tightened (`!http !no cert`) before the button goes.
        let both = (header.contains("! plain http")
            || header.contains("! http")
            || header.contains("!http"))
            && (header.contains("! no cert") || header.contains("!no cert"));
        // At 60 columns only the combined word fits next to the state.
        assert!(
            both || (w < 80 && (header.contains("! insecure") || header.contains("!insecure"))),
            "{w}x{h}: {header:?}\n{}",
            a.screen()
        );
    }
    a.resize(80, 24);
    a.settle();
    assert_screen!(a, "oracle_insecure_markers");
    // One marker alone keeps its own short form.
    let mut t = ready();
    t.setup.server = "oast.invalid:9".into();
    t.setup.plain_http = true;
    t.health = OastHealth::Unreachable {
        since: at(15, 31, 18),
        error: "refused".into(),
        client: true,
    };
    let one = app(t, 60, 16);
    assert!(
        one.screen().contains("! http ✗ unreachable"),
        "{}",
        one.screen()
    );
}

/// ST0 (U4): the context line's server status at 80 and 60 columns,
/// healthy, insecure (both markers) and unreachable. The markers tighten
/// (`!http !no cert`) before the server name or the button goes where
/// that keeps them.
#[test]
fn the_oracle_header_at_80_and_60_columns() {
    fn down() -> OastHealth {
        OastHealth::Unreachable {
            since: at(15, 31, 18),
            error: "refused".into(),
            client: true,
        }
    }
    fn insecure() -> Oracle {
        let mut t = ready();
        t.setup.server_url = "http://oast.invalid:9".into();
        t.setup.server = "oast.invalid:9".into();
        t.setup.plain_http = true;
        t.setup.no_cert_check = true;
        t
    }
    fn unreachable() -> Oracle {
        let mut t = ready();
        t.health = down();
        t
    }
    fn insecure_down() -> Oracle {
        let mut t = insecure();
        t.health = down();
        t
    }
    type Make = fn() -> Oracle;
    let cases: [(&str, Make); 4] = [
        ("healthy", ready),
        ("insecure", insecure),
        ("unreachable", unreachable),
        ("insecure unreachable", insecure_down),
    ];
    let mut table = String::new();
    for (w, h) in [(80u16, 24u16), (60, 16)] {
        for (name, make) in cases {
            let a = app(make(), w, h);
            let line = a
                .screen()
                .lines()
                .nth(a.below_bar(1))
                .unwrap_or_default()
                .to_owned();
            table.push_str(&format!("{name:>20} {w:>3} │{}\n", line.trim_end()));
            if name.contains("unreachable") {
                assert!(line.contains("✗ unreachable"), "{name} {w}: {line}");
            }
            if name.starts_with("insecure") {
                // The markers are never dropped (§12.1).
                assert!(
                    line.contains("http") || line.contains("insecure"),
                    "{name} {w}: {line}"
                );
            }
        }
    }
    let at80 = |name: &str| {
        table
            .lines()
            .find(|l| l.trim_start().starts_with(&format!("{name}  80")))
            .unwrap_or_default()
            .to_owned()
    };
    // Signals has no view tabs on this line: at 80 the server, both markers
    // in full and `[ Retry ]` fit.
    let line = at80("insecure unreachable");
    let full = "oast.invalid:9 ! plain http ! no cert check ✗ unreachable [ Retry ]";
    assert!(line.contains(full), "{line}");
    let wide = app(insecure_down(), 96, 30);
    let line = wide
        .screen()
        .lines()
        .nth(wide.below_bar(1))
        .unwrap_or_default()
        .to_owned();
    let wider = "oast.invalid:9 ! plain http ! no cert check ✗ unreachable [ Retry now ]";
    assert!(line.contains(wider), "{line}");
    // Without markers the server and `[ Retry ]` both stay at 80.
    let line = at80("unreachable");
    assert!(line.contains("oast.fun ✗ unreachable"), "{line}");
    assert!(line.contains("[ Retry"), "{line}");
    insta::assert_snapshot!("oracle_header_80_and_60", table);
}

#[test]
fn alt_c_without_a_client_says_why_from_any_tool() {
    let mut a = App::sized(80, 24);
    a.keys("alt+c");
    assert_eq!(a.toast(), crate::engine::OAST_OFF);
    let mut a = App::sized(80, 24);
    a.state.oast = OastHealth::Starting;
    a.install(view(Oracle::with_setup(setup())));
    a.state.active = ToolId::Proxy.tab();
    a.keys("alt+c");
    assert_eq!(a.toast(), text::NOT_READY_COPY);
    assert_eq!(a.active(), ToolId::Proxy, "copying never switches tools");
    a.keys("alt+shift+c");
    assert_eq!(a.active(), ToolId::Oast);
}

#[test]
fn insert_without_an_editor_and_read_only_fall_through() {
    let mut a = App::sized(80, 24);
    a.state.oast = OastHealth::Ok;
    let mut t = ready();
    t.health = OastHealth::Ok;
    a.install(view(t));
    a.state.active = ToolId::Proxy.tab();
    // From the palette (a list has focus): it says how to copy.
    a.keys("ctrl+shift+p");
    a.type_text("Insert Oracle payload");
    a.keys("enter");
    assert_eq!(a.toast(), "Focus an editor to insert · Alt+C copies");
}

/// QA-28: in Recast and Ritual with no editor focused, the editor
/// context's Alt+C (insert) copies a payload like the global key, and from
/// the palette the toast names a working key, never `(unbound)`. (Transmuter
/// was here while it was a placeholder; since G2 its panels are editors,
/// where Alt+C inserts.)
#[test]
fn qa_alt_c_copies_where_no_editor_has_focus() {
    for tool in [ToolId::Recast, ToolId::Ritual] {
        let mut a = App::sized(100, 30);
        a.state.oast = OastHealth::Ok;
        a.install(view(ready()));
        a.state.active = tool.tab();
        a.state.dirty = true;
        a.settle();
        assert!(
            a.state
                .active_tool()
                .and_then(|t| t.focused_editor())
                .is_none(),
            "{tool:?} has an editor focused"
        );
        a.keys("alt+c");
        // No engine here: the copy is attempted and says why it failed;
        // it is not the "focus an editor" refusal.
        assert_eq!(a.toast(), text::NOT_READY_COPY, "{tool:?}");
        a.keys("ctrl+shift+p");
        a.type_text("Insert Oracle payload");
        a.keys("enter");
        assert!(!a.toast().contains("(unbound)"), "{tool:?}: {}", a.toast());
        assert!(
            a.toast().starts_with("Focus an editor to insert · "),
            "{}",
            a.toast()
        );
    }
}

/// K6 end to end in the app with a real engine (MemoryBackend): insert at
/// the caret, replace a selection, each one undo step, read-only copies.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn k6_insert_in_recast_is_one_undo_step() {
    use crate::engine::{OastBackendChoice, OastOptions};
    use crate::testkit::RealEngine;
    let backend = hexe_core::oast::MemoryBackend::default();
    let mut rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
        o.oracle = Some(OastOptions {
            backend: OastBackendChoice::Custom(std::sync::Arc::new(backend.clone())),
            poll: hexe_core::oast::PollerConfig {
                interval: Duration::from_secs(3600),
                max_backoff: Duration::from_secs(3600),
            },
            consent: None,
        });
    })
    .await;
    let mut a = App::sized(100, 30);
    a.state.oast = OastHealth::Starting;
    a.install(view(Oracle::with_setup(setup())));
    a.attach(&rig);
    a.wait_for_health(&mut rig).await;
    a.keys("alt+shift+r ctrl+n");
    a.type_text("GET / HTTP/1.1\r\nHost: ");
    a.keys("alt+c");
    assert_eq!(a.toast(), text::INSERTED);
    let req = |a: &App| -> String {
        a.state
            .active_tool()
            .and_then(|t| t.focused_editor())
            .map(|f| f.editor.message().to_text_lossy().into_owned())
            .unwrap_or_default()
    };
    let after = req(&a);
    assert!(after.starts_with("GET / HTTP/1.1\r\nHost: "), "{after:?}");
    assert!(
        after.ends_with(".memory.oast.invalid") || after.contains('.'),
        "{after:?}"
    );
    assert_eq!(
        a.state
            .active_tool()
            .and_then(|t| crate::tools::sources_of(t).payload_note()),
        Some("Recast #1".to_owned())
    );
    // The payload is random (a real client): no snapshot, the bytes are checked.
    a.keys("ctrl+z");
    assert_eq!(req(&a), "GET / HTTP/1.1\r\nHost: ", "one undo step");
    // Replace a selection.
    a.keys("shift+left shift+left");
    a.keys("alt+c");
    let replaced = req(&a);
    assert!(
        replaced.starts_with("GET / HTTP/1.1\r\nHos"),
        "{replaced:?}"
    );
    assert!(!replaced.ends_with("t: "), "{replaced:?}");
    a.keys("ctrl+z");
    assert_eq!(req(&a), "GET / HTTP/1.1\r\nHost: ");
    // The response pane is read-only: Alt+C copies instead.
    a.keys("tab");
    a.keys("alt+c");
    assert_eq!(a.toast(), text::READ_ONLY);
    assert!(a.state.clipboard.internal().is_some());
    // The note shows up in the payload list. Payload records are written
    // in the background after the payload is made, so a query can race
    // the write: ask again until both are there (bounded).
    let h = rig.engine.handle();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let req_id = h.oast_payloads(0, 0);
        let list = rig
            .wait_for(
                "payloads",
                |n| matches!(n, EngineNotice::OastPayloads { request, .. } if *request == req_id),
            )
            .await;
        let notes: Vec<Option<String>> = match list {
            EngineNotice::OastPayloads { result: Ok(l), .. } => {
                l.iter().map(|p| p.record.note.clone()).collect()
            }
            other => panic!("{other:?}"),
        };
        let has = |s: &str| notes.iter().any(|n| n.as_deref() == Some(s));
        if has("Recast #1") && has("Copied") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "notes never recorded: {notes:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The focused editor's text (Recast request in these tests).
fn focused_text(a: &App) -> String {
    a.state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .map(|f| f.editor.message().to_text_lossy().into_owned())
        .unwrap_or_default()
}

/// QA-25 / §12.2 R1 in the app with a real engine: the privacy notice
/// arrives while the user types in a Recast editor. Keys in the first
/// second are swallowed (not answered, not typed into the editor); after
/// it, `y`/`Y`/`n` do nothing and Enter keeps Oracle off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qa_consent_dialog_cannot_be_accepted_by_a_stray_key() {
    use crate::engine::{OastBackendChoice, OastOptions};
    use crate::testkit::RealEngine;
    let backend = hexe_core::oast::MemoryBackend::default();
    let mut rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
        o.oracle = Some(OastOptions {
            backend: OastBackendChoice::Custom(std::sync::Arc::new(backend.clone())),
            poll: hexe_core::oast::PollerConfig {
                interval: Duration::from_secs(3600),
                max_backoff: Duration::from_secs(3600),
            },
            consent: Some("https://oast.fun".into()),
        });
    })
    .await;
    let mut a = App::sized(100, 30);
    a.state.oast = OastHealth::Starting;
    a.install(view(Oracle::with_setup(setup())));
    a.attach(&rig);
    a.keys("alt+shift+r ctrl+n");
    a.type_text("GET / HTTP/1.1\r\n");
    let typed = focused_text(&a);
    assert_eq!(typed, "GET / HTTP/1.1\r\n");
    a.wait_for_screen(&mut rig, "Turn on Oracle?").await;
    let open = |a: &App| matches!(a.state.overlay, Some(crate::app::Overlay::Dialog(_)));
    // Within the grace: typing and Enter are swallowed.
    a.type_text("x");
    a.keys("enter tab enter");
    assert!(open(&a), "answered inside the grace");
    a.tick(999);
    a.keys("enter");
    assert!(open(&a), "still inside the grace at 999 ms");
    assert_eq!(focused_text(&a), typed, "nothing reached the editor");
    // After it: no letter answers; Enter keeps it off.
    a.tick(1);
    a.keys("y shift+y n shift+n");
    assert!(open(&a), "letters do not answer");
    a.keys("enter");
    assert!(!open(&a));
    for _ in 0..crate::testkit::engine::polls(25) {
        if a.state.oast == OastHealth::Off {
            break;
        }
        a.pump(&mut rig, Duration::from_millis(25)).await;
    }
    assert_eq!(a.state.oast, OastHealth::Off, "Enter on open keeps it off");
    assert_eq!(focused_text(&a), typed);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// PC7 (§19): a plugin provider that cannot run leaves Oracle off with the
/// reason; the header names the provider's plugin, never a server, and no
/// server-URL warning shows.
#[test]
fn snapshot_provider_off_with_the_reason() {
    let cfg = OracleConfig {
        backend: crate::config::OracleSel::Plugin {
            plugin: "example.line-oast".into(),
            name: "line".into(),
        },
        server_url: Some("http://oracle.example:8080".into()),
        accept_invalid_certs: true,
        ..OracleConfig::default()
    };
    let setup = Setup::from_config(&cfg);
    assert_eq!(setup.server, "◇ example.line-oast");
    assert!(
        setup.warning().is_none(),
        "URL and cert settings are the built-ins'"
    );
    let mut t = Oracle::with_setup(setup);
    t.health = OastHealth::Stopped {
        reason: "◇ example.line-oast is not loaded".into(),
        new_client: false,
    };
    let mut a = app(t, 80, 24);
    // The stored tokens were read: there are none.
    let t = a.state.tools[ToolId::Oast.index()].as_any_mut();
    let Some(t) = t.and_then(|t| t.downcast_mut::<Signals>()) else {
        panic!("not Signals");
    };
    t.set_loaded_for_test();
    a.state.dirty = true;
    a.settle();
    let screen = a.screen();
    assert!(screen.contains("Oracle stopped"), "{screen}");
    assert!(
        screen.contains("◇ example.line-oast is not loaded"),
        "{screen}"
    );
    // QA-3011: the header names the plugin once, with the whole reason.
    let header = a
        .screen()
        .lines()
        .nth(a.below_bar(1))
        .unwrap_or_default()
        .to_owned();
    assert!(
        header.contains("✗ stopped · ◇ example.line-oast is not loaded"),
        "{header}"
    );
    assert_eq!(header.matches("example.line-oast").count(), 1, "{header}");
    assert_screen!(a, "oracle_provider_off");
}

impl App {
    /// Applies the rig's notices until Oracle reports `Ok`.
    async fn wait_for_health(&mut self, rig: &mut crate::testkit::RealEngine) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while self.state.oast != OastHealth::Ok {
            match tokio::time::timeout_at(deadline, rig.rx.recv()).await {
                Ok(Some(n)) => {
                    crate::app::apply_notices(&mut self.state, n, &mut rig.rx);
                    self.settle();
                }
                other => panic!("no Ok health: {other:?}"),
            }
        }
    }
}
