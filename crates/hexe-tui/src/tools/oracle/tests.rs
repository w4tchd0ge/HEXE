//! Oracle tool tests: state against a fake engine, the §14
//! snapshots, hostile content, and the app-level flows (copy, insert,
//! indicator, hit toasts, dialogs).

use std::cell::{Cell, RefCell};
use std::net::IpAddr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hexe_core::http::HttpMessage;
use hexe_core::oast::{
    DnsDetails, DnsQueryType, HttpDetails, HttpProtocol, Interaction, InteractionId,
    InteractionKind, InteractionSummary, OastError, OastQuery, OastSeq, Payload, PayloadId,
    PayloadRecord, PayloadSummary, PollReport, ServerLocation, SmtpDetails, SmtpProtocol,
    StoredInteraction,
};

use super::render::Col;
use super::*;
use crate::engine::EngineNotice;
use crate::testkit::{assert_screen, App};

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
    Query(OastQuery),
    Count(OastQuery),
    Load(OastSeq),
    Payloads,
    Records(Vec<PayloadId>),
    Note(PayloadId, Option<String>),
    Consent(bool),
    Reset,
}

/// A scripted engine: ids count up, payloads come from `pid`.
#[derive(Default)]
struct Fake {
    next: Cell<u64>,
    made: Cell<u32>,
    calls: RefCell<Vec<Call>>,
    refuse: Cell<Option<bool>>,
}

impl Fake {
    fn id(&self) -> RequestId {
        self.next.set(self.next.get() + 1);
        self.next.get()
    }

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
    fn query(&self, q: OastQuery) -> RequestId {
        self.calls.borrow_mut().push(Call::Query(q));
        self.id()
    }
    fn count(&self, q: OastQuery) -> RequestId {
        self.calls.borrow_mut().push(Call::Count(q));
        self.id()
    }
    fn load(&self, seq: OastSeq) -> RequestId {
        self.calls.borrow_mut().push(Call::Load(seq));
        self.id()
    }
    fn payloads(&self) -> RequestId {
        self.calls.borrow_mut().push(Call::Payloads);
        self.id()
    }
    fn records(&self, ids: Vec<PayloadId>) -> RequestId {
        self.calls.borrow_mut().push(Call::Records(ids));
        self.id()
    }
    fn set_note(&self, id: PayloadId, note: Option<String>) {
        self.calls.borrow_mut().push(Call::Note(id, note));
    }
    fn consent(&self, accept: bool) {
        self.calls.borrow_mut().push(Call::Consent(accept));
    }
    fn reset_client(&self) {
        self.calls.borrow_mut().push(Call::Reset);
    }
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
    t.clock = Some(at(23, 0, 0));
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

fn summary(
    seq: i64,
    kind: InteractionKind,
    n: u32,
    custom: Option<&str>,
    ip: &str,
    detail: &str,
    received: SystemTime,
) -> InteractionSummary {
    InteractionSummary {
        seq: OastSeq(seq),
        id: InteractionId::new(format!("i{seq}")),
        kind,
        payload_id: pid(n),
        custom_data: custom.map(str::to_owned),
        client_ip: ip.parse::<IpAddr>().unwrap_or_else(|e| panic!("{e}")),
        client_port: 51544,
        server_at: received,
        received_at: received,
        server: Some(ServerLocation::new("oast.fun")),
        detail: detail.to_owned(),
    }
}

fn stored(s: &InteractionSummary, f: impl FnOnce(&mut Interaction)) -> StoredInteraction {
    let mut i = Interaction {
        id: s.id.clone(),
        kind: s.kind,
        at: s.server_at,
        client_ip: s.client_ip,
        client_port: s.client_port,
        dns: None,
        http: None,
        smtp: None,
        payload_id: s.payload_id.clone(),
        custom_data: s.custom_data.clone(),
        server: s.server.clone(),
        provider: None,
    };
    f(&mut i);
    StoredInteraction {
        seq: s.seq,
        received_at: s.received_at,
        interaction: i,
    }
}

const HTTP_REQ: &[u8] = b"GET /x HTTP/1.1\r\nHost: ssrf1.c58bduhe008dovpvhvugmz6kfa5g00001.oast.fun\r\nUser-Agent: curl/8.5.0\r\nAccept: */*\r\n\r\n";
const HTTP_RESP: &[u8] =
    b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nServer: oast.fun\r\n\r\n<html><head></head><body>zaq</body></html>";
const DIG: &str = ";; opcode: QUERY, status: NOERROR, id: 4242\n;; flags: rd; QUERY: 1, ANSWER: 0\n\n;; QUESTION SECTION:\n;ssrf1.c58bduhe008dovpvhvugmz6kfa5g00001.oast.fun.\tIN\t A\n";
const SMTP: &str = "220 oast.fun ESMTP\r\nEHLO mail.target.test\r\n250-oast.fun\r\nMAIL FROM:<a@target.test>\r\n250 OK\r\nRCPT TO:<x@c58bduhe008dovpvhvugmz6kfa5g00002.oast.fun>\r\n250 OK\r\n";

/// The four rows of the §14 #4 table: an NS minimisation hit, the real A
/// hit, an HTTP request and an SMTP session.
fn rows() -> Vec<InteractionSummary> {
    vec![
        summary(
            10,
            InteractionKind::Dns,
            1,
            None,
            "192.0.2.53",
            "NS query",
            at(22, 23, 30),
        ),
        summary(
            11,
            InteractionKind::Dns,
            1,
            Some("ssrf1"),
            "192.0.2.53",
            "A query",
            at(22, 23, 31),
        ),
        summary(
            12,
            InteractionKind::Http,
            1,
            Some("ssrf1"),
            "203.0.113.7",
            "GET /x HTTP/1.1",
            at(22, 23, 32),
        ),
        summary(
            13,
            InteractionKind::Smtp,
            2,
            None,
            "2001:db8:85a3::8a2e:370:7334",
            "220 oast.fun ESMTP",
            at(22, 23, 40),
        ),
    ]
}

fn details(s: &InteractionSummary) -> StoredInteraction {
    stored(s, |i| match s.kind {
        InteractionKind::Dns => {
            i.dns = Some(DnsDetails {
                qtype: if s.detail == "NS query" {
                    DnsQueryType::Ns
                } else {
                    DnsQueryType::A
                },
                raw_query: DIG.as_bytes().to_vec(),
            });
        }
        InteractionKind::Http => {
            i.http = Some(HttpDetails {
                protocol: HttpProtocol::Http,
                request: HttpMessage::request(HTTP_REQ.to_vec()),
                response: Some(HttpMessage::response(HTTP_RESP.to_vec())),
            });
        }
        InteractionKind::Smtp => {
            i.smtp = Some(SmtpDetails {
                protocol: SmtpProtocol::Smtp,
                conversation: SMTP.to_owned(),
            });
        }
    })
}

fn summaries(list: &[(u32, Option<&str>, Option<&str>, u64)]) -> Vec<PayloadSummary> {
    list.iter()
        .map(|(n, custom, note, hits)| PayloadSummary {
            record: PayloadRecord {
                payload: payload(*n, *custom),
                created: at(22, 20, u64::from(*n)),
                note: note.map(str::to_owned),
            },
            hits: *hits,
        })
        .collect()
}

/// A ready tool with the rows and two payloads loaded through the fake.
fn loaded(fake: &Fake) -> Oracle {
    let mut t = ready();
    let mut c = cx();
    t.payloads.reload(Some(fake));
    let req = fake.next.get();
    t.notice(
        &EngineNotice::OastPayloads {
            request: req,
            result: Ok(summaries(&[
                (2, None, Some("Recast #3"), 1),
                (1, Some("ssrf1"), Some("Copied"), 3),
            ])),
        },
        Some(fake),
        &mut c,
    );
    for r in rows() {
        t.notice(
            &EngineNotice::OastInteraction(Box::new(r)),
            Some(fake),
            &mut c,
        );
    }
    t
}

/// Selects row `i` and answers its load with the details.
fn select(t: &mut Oracle, fake: &Fake, i: usize) {
    let mut c = cx();
    t.table.select(i);
    t.after_selection(Some(fake));
    let seq = t.table.selected().unwrap_or(OastSeq(0));
    let row = rows().into_iter().find(|r| r.seq == seq);
    let row = row.unwrap_or_else(|| panic!("no row {seq:?}"));
    t.notice(
        &EngineNotice::OastRecord {
            request: fake.next.get(),
            result: Ok(Some(Box::new(details(&row)))),
        },
        Some(fake),
        &mut c,
    );
}

/// Eye candy: Oracle over the sample hits and, with `extra`, one more
/// HTTP hit (seq 14), as a new interaction would add it.
pub(crate) fn eyecandy_oracle(extra: bool) -> Oracle {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    if extra {
        let r = summary(
            14,
            InteractionKind::Http,
            1,
            Some("ssrf1"),
            "203.0.113.9",
            "GET /callback HTTP/1.1",
            at(22, 24, 2),
        );
        t.notice(
            &EngineNotice::OastInteraction(Box::new(r)),
            Some(&fake),
            &mut cx(),
        );
    }
    t
}

/// The tool installed in an app at `w`x`h`, Oracle active.
fn app(t: Oracle, w: u16, h: u16) -> App {
    let mut a = App::sized(w, h);
    a.state.oast = t.health.clone();
    a.install(Box::new(t));
    a.state.active = ToolId::Oast.tab();
    a.state.dirty = true;
    a.settle();
    a.state.dirty = true;
    a.settle();
    a
}

/// E6: the app at `w`x`h` with Oracle showing an HTTP interaction's
/// request in the detail viewer.
pub(crate) fn http_detail_app(w: u16, h: u16) -> App {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    select(&mut t, &fake, 2);
    app(t, w, h)
}

/// E6: [`http_detail_app`] with the response part in the Render view,
/// showing `r`.
pub(crate) fn http_rendering_app(
    r: std::sync::Arc<hexe_core::render::Rendered>,
    w: u16,
    h: u16,
) -> App {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    select(&mut t, &fake, 2);
    t.act(&Action::Oast(OastCmd::ViewNext), Some(&fake), &mut cx());
    let Some(msg) = t.shown_response().cloned() else {
        panic!("a response");
    };
    t.render
        .show_for_test(&msg, crate::render_view::State::Ready(r));
    app(t, w, h)
}

// ---- state ----------------------------------------------------------------

#[test]
fn a_hit_adds_a_row_and_follow_keeps_the_newest_in_view() {
    let fake = Fake::default();
    let t = loaded(&fake);
    assert_eq!(t.table.rows().len(), 4);
    assert!(t.table.follow());
    assert_eq!(t.table.selected(), None, "a stream of hits selects nothing");
    assert!(
        !fake.calls().iter().any(|c| matches!(c, Call::Load(_))),
        "no record loads without a selection"
    );
    assert_eq!(t.table.total(), Some(4));
    // The payload list counts the hit.
    let hits: Vec<u64> = t.payloads.rows.iter().map(|p| p.hits).collect();
    assert_eq!(hits, [2, 6]);
}

/// §14 #8 / `proxy-history.md` §11 #1: new rows never move the selection;
/// once the next row would push it out of view, follow stops and the
/// badge counts.
#[test]
fn new_rows_keep_the_selection_and_raise_the_badge() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    t.table.set_view_rows(3);
    select(&mut t, &fake, 3);
    assert!(t.table.follow());
    let mut c = cx();
    for n in 0..5 {
        let r = summary(
            20 + n,
            InteractionKind::Dns,
            1,
            None,
            "192.0.2.1",
            "A query",
            at(22, 30, 0),
        );
        t.notice(
            &EngineNotice::OastInteraction(Box::new(r)),
            Some(&fake),
            &mut c,
        );
    }
    assert_eq!(t.table.selected(), Some(OastSeq(13)), "selection kept");
    assert_eq!(t.detail.seq, Some(OastSeq(13)), "detail kept");
    assert!(!t.table.follow());
    assert!(t.table.unseen() > 0);
    let idx = t.table.selected_index().unwrap_or(0);
    assert!(
        idx >= t.table.top() && idx < t.table.top() + 3,
        "still in view"
    );
    t.act(&Action::Oast(OastCmd::SelectNewest), Some(&fake), &mut c);
    assert_eq!(t.table.selected(), Some(OastSeq(24)));
    assert_eq!(t.table.unseen(), 0);
    assert!(t.table.follow());
    assert_eq!(
        fake.last(|c| matches!(c, Call::Load(_))),
        Some(Call::Load(OastSeq(24)))
    );
}

#[test]
fn selecting_loads_the_detail_and_http_switches_parts() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    let mut c = cx();
    t.act(&Action::ScrollDown, Some(&fake), &mut c);
    assert_eq!(t.table.selected(), Some(OastSeq(10)));
    assert_eq!(
        fake.last(|c| matches!(c, Call::Load(_))),
        Some(Call::Load(OastSeq(10)))
    );
    select(&mut t, &fake, 2);
    assert_eq!(t.detail.part, Some(Part::Request));
    let shown = |t: &Oracle| {
        t.detail
            .editor()
            .map(|e| e.message().as_bytes().to_vec())
            .unwrap_or_default()
    };
    assert_eq!(shown(&t), HTTP_REQ);
    t.act(&Action::Oast(OastCmd::ViewNext), Some(&fake), &mut c);
    assert_eq!(shown(&t), HTTP_RESP);
    t.act(&Action::Oast(OastCmd::ViewPrev), Some(&fake), &mut c);
    assert_eq!(shown(&t), HTTP_REQ);
    // Enter opens the detail; it is a read-only viewer.
    t.act(&Action::Confirm, Some(&fake), &mut c);
    assert_eq!(t.focus(), DETAIL);
    assert!(t
        .focused_editor()
        .is_some_and(|f| f.editor.options().read_only));
    // Ctrl+R preloads Recast aimed at the Oracle server, in a tab
    // named after the interaction (§4.2 R2).
    c.take_requests();
    t.act(&Action::SendToRecast, Some(&fake), &mut c);
    let seq = t.detail.seq.map(|s| s.0).unwrap_or_default();
    match c.take_requests().as_slice() {
        [AppRequest::SendToRecastAs {
            request,
            target,
            title,
            caution,
        }] => {
            assert_eq!(request.as_bytes(), HTTP_REQ);
            assert_eq!(target.host, "oast.fun");
            assert_eq!(target.port, 80);
            assert_eq!(*title, format!("Oracle #{seq}"));
            assert_eq!(*caution, text::RECAST_CAUTION);
        }
        other => panic!("{other:?}"),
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
    let rows = rows();
    let Some(http) = rows.iter().find(|r| r.kind == InteractionKind::Http) else {
        panic!("no HTTP row");
    };
    let mut i = details(http).interaction;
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

/// §4.2 R2 / §16 #3 in the app: Ctrl+R on an HTTP hit opens Recast on a
/// tab `Oracle #<seq>` aimed at the server, with the caution toast, and
/// sends nothing.
#[test]
fn snapshot_ctrl_r_names_the_recast_tab() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    select(&mut t, &fake, 2);
    let seq = t.detail.seq.map(|s| s.0).unwrap_or_default();
    let mut a = app(t, 100, 30);
    a.keys("ctrl+r");
    assert_eq!(a.toast(), "Recast #1 · Send adds a hit from you");
    a.keys("alt+shift+r");
    assert_eq!(a.active(), ToolId::Recast);
    assert!(
        a.screen().contains(&format!("Oracle #{seq}")),
        "{}",
        a.screen()
    );
    assert!(a.screen().contains("oast.fun"), "{}", a.screen());
    assert_screen!(a, "oracle_ctrl_r_recast");
}

#[test]
fn copy_makes_a_new_payload_noted_and_shown_in_the_bar() {
    let fake = Fake::default();
    let mut t = ready();
    let mut c = cx();
    t.act(&Action::Oast(OastCmd::CopyPayload), Some(&fake), &mut c);
    let reqs = c.take_requests();
    let copied = reqs.iter().find_map(|r| match r {
        AppRequest::Copy { text, .. } => Some(text.clone()),
        _ => None,
    });
    let want = payload(91, None).to_string();
    assert_eq!(copied.as_deref(), Some(want.as_str()));
    assert_eq!(t.last_copied.as_deref(), Some(want.as_str()));
    assert!(reqs
        .iter()
        .any(|r| matches!(r, AppRequest::Copy { what, .. } if *what == text::COPIED)));
    assert_eq!(fake.calls()[0], Call::Generate(None, Some("Copied".into())));
    t.act(&Action::Oast(OastCmd::CopyPayloadUrl), Some(&fake), &mut c);
    assert_eq!(
        t.last_copied.as_deref(),
        Some(format!("http://{}", payload(92, None)).as_str())
    );
    assert!(fake
        .calls()
        .contains(&Call::Generate(None, Some("Copied as URL".into()))));
    assert_eq!(toasts(&mut c), [format!("Copied {}", text::COPIED_URL)]);
    // No client yet / off: nothing copied, says why.
    fake.refuse.set(Some(false));
    t.act(&Action::Oast(OastCmd::CopyPayload), Some(&fake), &mut c);
    assert_eq!(toasts(&mut c), [text::NOT_READY_COPY]);
    fake.refuse.set(Some(true));
    t.act(&Action::Oast(OastCmd::CopyPayload), Some(&fake), &mut c);
    assert_eq!(toasts(&mut c), [crate::engine::OAST_OFF]);
}

/// UA2 (ORACLE-01): Show Oracle payloads while Oracle is off says why
/// instead of doing nothing.
#[test]
fn show_payloads_while_off_says_oracle_is_off() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    t.health = OastHealth::Off;
    let mut c = cx();
    t.act(&Action::Oast(OastCmd::ShowPayloads), Some(&fake), &mut c);
    assert_eq!(t.view, View::Interactions);
    assert_eq!(toasts(&mut c), [crate::engine::OAST_OFF]);
}

#[test]
fn custom_data_field_validates_and_copies() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    let mut c = cx();
    t.act(&Action::Oast(OastCmd::ShowPayloads), Some(&fake), &mut c);
    assert_eq!(t.view, View::Payloads);
    t.act(
        &Action::Oast(OastCmd::CopyPayloadCustom),
        Some(&fake),
        &mut c,
    );
    assert_eq!(t.focus_chain()[0], Context::TextInput);
    for ch in "SSRF-2".chars() {
        let chord = KeyChord::new(Mods::NONE, Key::Char(ch));
        t.act(&Action::Key(chord), Some(&fake), &mut c);
    }
    assert!(!t.field.as_ref().is_some_and(Field::valid));
    let enter = Action::Key(KeyChord::new(Mods::NONE, Key::Enter));
    t.act(&enter, Some(&fake), &mut c);
    assert!(t.field.is_some(), "Enter does nothing while invalid");
    assert!(!fake.calls().iter().any(|c| matches!(c, Call::Generate(..))));
    for _ in 0..2 {
        let bs = Action::Key(KeyChord::new(Mods::NONE, Key::Backspace));
        t.act(&bs, Some(&fake), &mut c);
    }
    t.act(&enter, Some(&fake), &mut c);
    assert!(t.field.is_none());
    assert!(fake
        .calls()
        .contains(&Call::Generate(Some("ssrf".into()), Some("Copied".into()))));
    // Esc (the payloads binding) cancels an open field rather than leaving.
    t.act(
        &Action::Oast(OastCmd::CopyPayloadCustom),
        Some(&fake),
        &mut c,
    );
    t.act(
        &Action::Oast(OastCmd::ShowInteractions),
        Some(&fake),
        &mut c,
    );
    assert!(t.field.is_none());
    assert_eq!(t.view, View::Payloads);
}

#[test]
fn notes_are_edited_and_saved_through_the_engine() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    let mut c = cx();
    t.act(&Action::Oast(OastCmd::ShowPayloads), Some(&fake), &mut c);
    t.act(&Action::Oast(OastCmd::PayloadNote), Some(&fake), &mut c);
    assert_eq!(t.field.as_ref().map(|f| f.text.text()), Some("Recast #3"));
    for _ in 0.."Recast #3".len() {
        let bs = Action::Key(KeyChord::new(Mods::NONE, Key::Backspace));
        t.act(&bs, Some(&fake), &mut c);
    }
    t.act(
        &Action::Paste("staging webhook".into()),
        Some(&fake),
        &mut c,
    );
    t.act(&Action::Confirm, Some(&fake), &mut c);
    assert_eq!(
        fake.last(|c| matches!(c, Call::Note(..))),
        Some(Call::Note(pid(2), Some("staging webhook".into())))
    );
    assert_eq!(
        t.notes.get(&pid(2)).map(String::as_str),
        Some("staging webhook")
    );
    assert_eq!(
        t.payloads.rows[0].record.note.as_deref(),
        Some("staging webhook")
    );
    // Enter on a payload shows its interactions.
    t.act(&Action::Oast(OastCmd::FilterPayload), Some(&fake), &mut c);
    assert_eq!(t.view, View::Interactions);
    assert_eq!(t.table.filter().payload, Some(pid(2)));
    assert_eq!(t.table.rows().len(), 1);
}

#[test]
fn poll_now_reports_its_outcome_once() {
    let fake = Fake::default();
    let mut t = ready();
    let mut c = cx();
    t.act(&Action::OastPollNow, Some(&fake), &mut c);
    t.act(&Action::OastPollNow, Some(&fake), &mut c);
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
    t.notice(&report(true, 0, false), Some(&fake), &mut c);
    assert!(toasts(&mut c).is_empty(), "a scheduled poll is silent");
    t.notice(&report(true, 0, true), Some(&fake), &mut c);
    assert_eq!(toasts(&mut c), [text::POLLED_NONE]);
    assert_eq!(t.last_ok, Some(at(22, 24, 0)));
    t.act(&Action::OastPollNow, Some(&fake), &mut c);
    t.notice(&report(false, 0, true), Some(&fake), &mut c);
    assert_eq!(toasts(&mut c), [text::POLL_FAILED]);
    t.act(&Action::OastPollNow, Some(&fake), &mut c);
    t.notice(&report(true, 3, true), Some(&fake), &mut c);
    assert!(toasts(&mut c).is_empty(), "hits need no toast here");
}

#[test]
fn the_privacy_notice_gates_registration() {
    let fake = Fake::default();
    let mut t = Oracle::with_setup(setup());
    let mut c = cx();
    t.notice(
        &EngineNotice::OastConsent {
            server: "https://oast.fun".into(),
        },
        Some(&fake),
        &mut c,
    );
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
    assert_eq!(fake.calls(), [Call::Consent(true)]);
    // Declining keeps it off for the session.
    let mut t = Oracle::with_setup(setup());
    t.notice(
        &EngineNotice::OastConsent {
            server: "https://oracle.internal".into(),
        },
        Some(&fake),
        &mut c,
    );
    t.answer(when_free(&mut c).id, false, Some(&fake));
    t.notice(
        &EngineNotice::OastStatus(OastHealth::Off),
        Some(&fake),
        &mut c,
    );
    assert!(t.declined && t.is_off());
    assert_eq!(fake.last(|_| true), Some(Call::Consent(false)));
    let own = Oracle::consent_dialog("https://oracle.internal");
    assert!(own.message[0].contains("(your server)"));
    assert!(own.message[1].starts_with("The server's operator sees every hit"));
    assert!(own.message[1].contains("SMTP sessions. Test only systems"));
    assert!(!own.message[1].contains("Self-host"), "already self-hosted");
}

/// A plugin provider's notice names the plugin and every granted host in
/// full, never cut (QA-3010).
#[test]
fn a_provider_notice_names_the_plugin_and_its_hosts_whole() {
    let d = Oracle::consent_dialog("◇ example.line-oast (127.0.0.1, oast.example.org)");
    assert_eq!(
        d.message[0],
        "Server: ◇ example.line-oast (127.0.0.1, oast.example.org)"
    );
    assert!(d.message[1].starts_with("The server's operator sees every hit"));
    assert!(!d.message[1].contains("Self-host"));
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
    t.act(&Action::OastNewClient, Some(&fake), &mut c);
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
    t.act(&Action::OastNewClient, Some(&fake), &mut c);
    assert!(c.take_requests().is_empty());
    t.answer(d.id, false, Some(&fake));
    assert!(fake.calls().is_empty());
    t.last_copied = Some("old.oast.fun".into());
    t.act(&Action::OastNewClient, Some(&fake), &mut c);
    let id = when_free(&mut c).id;
    // The first dialog's id answers nothing any more.
    t.answer(d.id, true, Some(&fake));
    assert!(fake.calls().is_empty());
    t.answer(id, true, Some(&fake));
    assert_eq!(fake.calls(), [Call::Reset]);
    assert_eq!(t.last_copied, None, "old payloads stop reporting");
    // QA-27: an unusable saved client asks too (old payloads stop
    // reporting either way); nothing resets before the answer.
    fake.clear();
    c.take_requests();
    t.health = OastHealth::Stopped {
        reason: "saved client mismatch".into(),
        new_client: true,
    };
    t.act(&Action::OastNewClient, Some(&fake), &mut c);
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
    t.act(&Action::OastNewClient, Some(&fake), &mut c);
    let consent = EngineNotice::OastConsent {
        server: "https://oast.fun".into(),
    };
    t.notice(&consent, Some(&fake), &mut c);
    t.notice(&consent, Some(&fake), &mut c);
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
    assert_eq!(fake.calls(), [Call::Consent(false)]);
    t.answer(*new_client, true, Some(&fake));
    assert_eq!(fake.calls(), [Call::Consent(false), Call::Reset]);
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
    a.install(Box::new(Oracle::with_setup(setup())));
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
fn filters_query_the_store_and_filter_live_rows() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    let mut c = cx();
    fake.clear();
    t.act(
        &Action::Oast(OastCmd::FilterKind(InteractionKind::Dns)),
        Some(&fake),
        &mut c,
    );
    assert_eq!(t.table.rows().len(), 2);
    let q = fake.last(|c| matches!(c, Call::Query(_)));
    assert!(matches!(q, Some(Call::Query(q)) if q.kind == Some(InteractionKind::Dns)));
    t.act(
        &Action::Oast(OastCmd::FilterKind(InteractionKind::Http)),
        Some(&fake),
        &mut c,
    );
    // Two kinds: the store query has none, two counts are summed.
    let q = fake.last(|c| matches!(c, Call::Query(_)));
    assert!(matches!(q, Some(Call::Query(q)) if q.kind.is_none()));
    let counts = fake
        .calls()
        .iter()
        .rev()
        .take_while(|c| !matches!(c, Call::Query(_)))
        .filter(|c| matches!(c, Call::Count(q) if q.kind.is_some()))
        .count();
    assert_eq!(counts, 2);
    // A live SMTP hit is filtered out; a DNS one is shown.
    let smtp = summary(
        30,
        InteractionKind::Smtp,
        1,
        None,
        "192.0.2.9",
        "220 x",
        at(23, 0, 0),
    );
    let dns = summary(
        31,
        InteractionKind::Dns,
        1,
        None,
        "192.0.2.9",
        "A query",
        at(23, 0, 1),
    );
    let page = fake.next.get() - 3;
    t.notice(
        &EngineNotice::OastPage {
            request: page,
            result: Ok(Vec::new()),
        },
        Some(&fake),
        &mut c,
    );
    t.notice(
        &EngineNotice::OastInteraction(Box::new(smtp)),
        Some(&fake),
        &mut c,
    );
    t.notice(
        &EngineNotice::OastInteraction(Box::new(dns)),
        Some(&fake),
        &mut c,
    );
    let seqs: Vec<i64> = t.table.rows().iter().map(|r| r.seq.0).collect();
    assert_eq!(seqs, [31]);
    t.act(&Action::Oast(OastCmd::FilterClear), Some(&fake), &mut c);
    assert!(!t.table.filter().active());
}

#[test]
fn a_page_merges_hits_that_arrived_while_it_was_in_flight() {
    let fake = Fake::default();
    let mut t = ready();
    let mut c = cx();
    t.table.requery(Some(&fake));
    let page = 1;
    // Arrived after the page was read (seq 3) and before (seq 2).
    for (seq, sec) in [(2, 1), (3, 2)] {
        let r = summary(
            seq,
            InteractionKind::Dns,
            1,
            None,
            "192.0.2.1",
            "A query",
            at(1, 0, sec),
        );
        t.notice(
            &EngineNotice::OastInteraction(Box::new(r)),
            Some(&fake),
            &mut c,
        );
    }
    let in_page = vec![
        summary(
            2,
            InteractionKind::Dns,
            1,
            None,
            "192.0.2.1",
            "A query",
            at(1, 0, 1),
        ),
        summary(
            1,
            InteractionKind::Dns,
            1,
            None,
            "192.0.2.1",
            "A query",
            at(1, 0, 0),
        ),
    ];
    t.notice(
        &EngineNotice::OastPage {
            request: page,
            result: Ok(in_page),
        },
        Some(&fake),
        &mut c,
    );
    let seqs: Vec<i64> = t.table.rows().iter().map(|r| r.seq.0).collect();
    assert_eq!(seqs, [1, 2, 3], "no duplicate, none lost");
}

/// QA K5: the table holds at most `CAP` rows however hits arrive: live,
/// or buffered behind a page that is slow to answer (the buffer is
/// bounded too, and keeps the newest).
#[test]
fn qa_table_and_its_in_flight_buffer_stay_capped() {
    let fake = Fake::default();
    let mut t = ready();
    let mut c = cx();
    let n = i64::try_from(table::CAP).unwrap_or(0) + 50;
    let hit = |seq: i64| {
        summary(
            seq,
            InteractionKind::Dns,
            1,
            None,
            "192.0.2.1",
            "A query",
            at(1, 0, 0),
        )
    };
    for seq in 1..=n {
        t.table.on_added(&hit(seq));
    }
    assert_eq!(t.table.rows().len(), table::CAP);
    assert_eq!(t.table.rows().back().map(|r| r.seq.0), Some(n));
    // Behind a page in flight.
    let mut t = ready();
    t.table.requery(Some(&fake));
    let page = 1;
    for seq in 1..=n {
        t.notice(
            &EngineNotice::OastInteraction(Box::new(hit(seq))),
            Some(&fake),
            &mut c,
        );
    }
    t.notice(
        &EngineNotice::OastPage {
            request: page,
            result: Ok(Vec::new()),
        },
        Some(&fake),
        &mut c,
    );
    assert_eq!(t.table.rows().len(), table::CAP);
    assert_eq!(t.table.rows().front().map(|r| r.seq.0), Some(51));
    assert_eq!(t.table.rows().back().map(|r| r.seq.0), Some(n));
}

/// Roles-tables (docs/design/roles/tables.md §2.1): the interactions table
/// sorts by the column a header click runs — again on the same column
/// reverses — the selection (an arrival number) survives the re-order, and
/// a live hit lands at its sorted position. The default arrival sort keeps
/// today's order; Note is display-only.
#[test]
fn the_interactions_table_sorts_by_column_and_keeps_the_selection() {
    let mut t = ready();
    let hit = |seq: i64, kind: InteractionKind, detail: &str| {
        summary(seq, kind, 1, None, "192.0.2.1", detail, at(1, 0, 0))
    };
    for (seq, kind, detail) in [
        (1, InteractionKind::Dns, "b query"),
        (2, InteractionKind::Http, "a request"),
        (3, InteractionKind::Dns, "a query"),
    ] {
        t.table.on_added(&hit(seq, kind, detail));
    }
    let seqs = |t: &Oracle| t.table.rows().iter().map(|r| r.seq.0).collect::<Vec<_>>();
    assert_eq!(seqs(&t), [1, 2, 3], "arrival order by default");

    // Select #2, then sort by Type: Dns (rank 0) before Http (rank 1),
    // stable within a kind.
    t.table.select(1);
    assert!(t.table.sort_by(Col::Type));
    assert_eq!(seqs(&t), [1, 3, 2]);
    assert_eq!(
        t.table.selected(),
        Some(OastSeq(2)),
        "the selection survives"
    );

    // The same column again reverses.
    assert!(t.table.sort_by(Col::Type));
    assert_eq!(seqs(&t), [2, 1, 3]);
    assert_eq!(t.table.selected(), Some(OastSeq(2)));

    // A new column starts ascending: back to the arrival order.
    assert!(t.table.sort_by(Col::Seq));
    assert_eq!(seqs(&t), [1, 2, 3]);

    // A live hit appends under the arrival sort…
    t.table.on_added(&hit(4, InteractionKind::Dns, "c query"));
    assert_eq!(seqs(&t), [1, 2, 3, 4]);

    // …and lands at its sorted position under another sort.
    assert!(t.table.sort_by(Col::Detail));
    assert_eq!(
        seqs(&t),
        [3, 2, 1, 4],
        "a query, a request, b query, c query"
    );
    assert_eq!(t.table.selected(), Some(OastSeq(2)));
    t.table.on_added(&hit(5, InteractionKind::Dns, "aa query"));
    assert_eq!(
        seqs(&t),
        [3, 2, 5, 1, 4],
        "the hit lands at its sorted place"
    );
    assert_eq!(t.table.selected(), Some(OastSeq(2)));

    // Note is display-only.
    assert!(!t.table.sort_by(Col::Note));
}

/// Roles-tables: a press on a sortable header heading is a node whose
/// press sorts by that column (again: reverses) — the click the tree
/// offers, run through the app's own mouse handling.
#[test]
fn a_header_press_sorts_the_interactions_table() {
    let mut a = http_detail_app(120, 40);
    let utc = Action::Oast(OastCmd::SortBy(Col::Utc));
    let (x, y) = a.find(|t| matches!(t, HitTarget::Button(b) if **b == utc));
    assert!(
        a.hits().node_at(x, y).is_some(),
        "the UTC heading is a node"
    );
    let line_of = |a: &App, text: &str| {
        a.screen()
            .lines()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text} on screen:\n{}", a.screen()))
    };
    let (ns, smtp) = (line_of(&a, "NS query"), line_of(&a, "220 oast.fun ESMTP"));
    assert!(ns < smtp, "arrival order by default");
    // A press sorts ascending (the arrival order here); a second press on
    // the same heading reverses it.
    a.click(x, y);
    a.click(x, y);
    let (ns, smtp) = (line_of(&a, "NS query"), line_of(&a, "220 oast.fun ESMTP"));
    assert!(smtp < ns, "descending after the second press");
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
fn ns_minimisation_rows_are_recognised() {
    let r = rows();
    assert!(is_ns_minimisation(&r[0]));
    assert!(!is_ns_minimisation(&r[1]));
    let mut with_custom = r[0].clone();
    with_custom.custom_data = Some("x".into());
    assert!(!is_ns_minimisation(&with_custom));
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

// ---- snapshots (§14) ----------------------------------------------------------

#[test]
fn snapshot_off() {
    for (w, h) in [(80, 24), (60, 16), (200, 60)] {
        let mut a = App::sized(w, h);
        a.state.config_dir = "~/.config/hexe".into();
        a.state.active = ToolId::Oast.tab();
        a.state.dirty = true;
        a.settle();
        assert_screen!(a, "oracle_off");
    }
    let mut t = Oracle::with_setup(setup());
    t.declined = true;
    t.health = OastHealth::Off;
    let a = app(t, 80, 24);
    assert!(a.screen().contains("Turned off for this session"));
}

#[test]
fn snapshot_starting_and_stopped() {
    let t = Oracle::with_setup(setup());
    let a = app(t, 80, 24);
    assert_screen!(a, "oracle_starting");
    let mut t = Oracle::with_setup(setup());
    t.health = OastHealth::Stopped {
        reason: "saved client mismatch".into(),
        new_client: true,
    };
    let a = app(t, 80, 24);
    assert_screen!(a, "oracle_stopped_new_client");
    // The crumb's short form at 80 columns (QA-2758).
    let (x, y) = a.find_text("[ New client ]");
    assert!(matches!(
        a.hits().hit(x + 2, y),
        Some(HitTarget::Button(b)) if b.as_ref() == &Action::OastNewClient
    ));
}

#[test]
fn snapshot_ok_empty_states() {
    let fake = Fake::default();
    let mut t = ready();
    t.payloads.loaded = true;
    let a = app(t, 80, 24);
    assert_screen!(a, "oracle_no_payloads");
    let mut t = ready();
    t.payloads.reload(Some(&fake));
    t.notice(
        &EngineNotice::OastPayloads {
            request: fake.next.get(),
            result: Ok(summaries(&[
                (2, None, Some("Copied"), 0),
                (1, None, None, 0),
            ])),
        },
        Some(&fake),
        &mut cx(),
    );
    let a = app(t, 80, 24);
    assert_screen!(a, "oracle_no_interactions");
}

#[test]
fn snapshot_table_with_http_request_and_response() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    select(&mut t, &fake, 2);
    let mut a = app(t, 80, 24);
    assert_screen!(a, "oracle_table_http_request");
    // The NS row is muted (theme token), the selected row is not.
    let styled = a.styled();
    assert!(styled.contains("text_muted"), "{styled}");
    let (x, y) = a.find_text(" Response ");
    a.click(x + 1, y);
    assert_screen!(a, "oracle_table_http_response");
    for (w, h) in [(200, 60)] {
        let mut t = loaded(&fake);
        select(&mut t, &fake, 2);
        let a = app(t, w, h);
        assert_screen!(a, "oracle_table_http_request");
    }
}

/// A6: the Oracle table in 16 colours (traced tokens, reverse
/// states) and with no colour at all; the selected row is reverse video and
/// keeps its `▸` marker.
#[test]
fn styled_table_low_colour() {
    use crate::theme::{Depth, Theme, Variant};
    let fake = Fake::default();
    let mut t = loaded(&fake);
    select(&mut t, &fake, 2);
    let mut a = app(t, 80, 24);
    insta::assert_snapshot!("oracle_table_80x24_c16", a.styled_at(Depth::C16));
    let none = a.styled_with(Theme::builtin(Variant::Dark, Depth::None));
    let row = none
        .lines()
        .position(|l| l.starts_with("▸ "))
        .and_then(|i| none.lines().nth(i + 1))
        .unwrap_or_default();
    assert!(row.contains("default r"), "{none}");
    insta::assert_snapshot!("oracle_table_80x24_no_color", none);
}

#[test]
fn snapshot_dns_smtp_and_binary_details() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    select(&mut t, &fake, 1);
    assert_screen!(app(t, 80, 24), "oracle_detail_dns_text");
    let mut t = loaded(&fake);
    select(&mut t, &fake, 3);
    assert_screen!(app(t, 80, 24), "oracle_detail_smtp");
    let mut t = loaded(&fake);
    t.table.select(1);
    t.after_selection(Some(&fake));
    let bin = stored(&rows()[1], |i| {
        i.dns = Some(DnsDetails {
            qtype: DnsQueryType::A,
            raw_query: vec![
                0x10, 0x92, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, b's',
                b's', b'r', b'f', b'1', 0x00, 0x00, 0x01, 0x00, 0x01,
            ],
        });
    });
    t.notice(
        &EngineNotice::OastRecord {
            request: fake.next.get(),
            result: Ok(Some(Box::new(bin))),
        },
        Some(&fake),
        &mut cx(),
    );
    let a = app(t, 80, 24);
    assert_screen!(a, "oracle_detail_dns_binary");
    assert!(a.screen().contains("00000000"), "hex view:\n{}", a.screen());
}

#[test]
fn snapshot_narrow_tables() {
    let fake = Fake::default();
    for (w, h) in [(72, 24), (60, 16)] {
        let mut t = loaded(&fake);
        select(&mut t, &fake, 2);
        let a = app(t, w, h);
        assert_screen!(a, "oracle_table_narrow");
    }
    let mut t = loaded(&fake);
    select(&mut t, &fake, 2);
    let a = app(t, 60, 16);
    assert!(
        !a.screen().contains("Copy new"),
        "no payload bar at 16 rows"
    );
}

#[test]
fn snapshot_wide_table_with_dates() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    t.clock = Some(at(24 * 3, 0, 0));
    select(&mut t, &fake, 2);
    let a = app(t, 200, 60);
    assert_screen!(a, "oracle_table_dates");
    let s = a.screen();
    for col in [
        "#",
        "Note",
        "Client IP",
        "Custom",
        "10-31 22:23:32",
        "Recast #3",
    ] {
        assert!(s.contains(col), "{col} missing:\n{s}");
    }
}

#[test]
fn snapshot_badge_with_a_kept_selection() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    select(&mut t, &fake, 0);
    let mut c = cx();
    for n in 0..12 {
        let r = summary(
            40 + n,
            InteractionKind::Dns,
            1,
            Some("ssrf1"),
            "192.0.2.53",
            "AAAA query",
            at(22, 40, u64::try_from(n).unwrap_or(0)),
        );
        t.notice(
            &EngineNotice::OastInteraction(Box::new(r)),
            Some(&fake),
            &mut c,
        );
    }
    let mut a = app(t, 80, 24);
    assert_screen!(a, "oracle_badge");
    assert!(a.screen().contains("new ↓"));
    // The badge selects the newest.
    let (x, y) = a.find_text("new ↓");
    a.click(x, y);
    assert!(a.screen().contains("Interaction #51"), "{}", a.screen());
}

#[test]
fn snapshot_chips_and_no_match() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    let mut c = cx();
    t.act(
        &Action::Oast(OastCmd::FilterKind(InteractionKind::Http)),
        Some(&fake),
        &mut c,
    );
    t.table.set_payload(Some(pid(1)), Some(&fake));
    assert_screen!(app(t, 80, 24), "oracle_chips");
    let mut t = loaded(&fake);
    t.table.set_payload(Some(pid(3)), Some(&fake));
    let a = app(t, 80, 24);
    assert_screen!(a, "oracle_no_match");
    assert!(a.screen().contains("No matching interactions"));
}

#[test]
fn snapshot_unreachable_with_and_without_rows() {
    let fake = Fake::default();
    let down = OastHealth::Unreachable {
        since: at(22, 10, 5),
        error: "oracle server unreachable: connect timed out".into(),
        client: true,
    };
    let mut t = loaded(&fake);
    t.health = down.clone();
    let a = app(t, 80, 24);
    assert_screen!(a, "oracle_unreachable_rows");
    let mut t = ready();
    t.health = down;
    t.payloads.loaded = true;
    let a = app(t, 80, 24);
    assert_screen!(a, "oracle_unreachable_empty");
    assert!(a.screen().contains("[ Retry now ]"));
}

#[test]
fn snapshot_payloads_view_and_custom_field() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    let mut c = cx();
    t.act(&Action::Oast(OastCmd::ShowPayloads), Some(&fake), &mut c);
    t.notice(
        &EngineNotice::OastPayloads {
            request: fake.next.get(),
            result: Ok(summaries(&[
                (2, None, Some("Recast #3"), 1),
                (1, Some("ssrf1"), Some("Copied"), 3),
            ])),
        },
        Some(&fake),
        &mut c,
    );
    t.act(
        &Action::Oast(OastCmd::CopyPayloadCustom),
        Some(&fake),
        &mut c,
    );
    t.act(&Action::Paste("bad-data".into()), Some(&fake), &mut c);
    let a = app(t, 80, 24);
    assert_screen!(a, "oracle_payloads_field");
    assert!(a.screen().contains(text::CUSTOM_INVALID));
}

/// §14 #12: server text with ESC, U+202E, U+200B and a combining mark is
/// `·` in cells and escaped in the viewer; no raw control reaches the
/// buffer.
#[test]
fn hostile_content_never_reaches_the_terminal_raw() {
    let fake = Fake::default();
    let mut t = ready();
    let nasty = "x\u{1b}[2J\u{202e}evil\u{200b}e\u{301}";
    let mut r = summary(
        1,
        InteractionKind::Smtp,
        1,
        Some(nasty),
        "192.0.2.66",
        nasty,
        at(22, 0, 0),
    );
    r.detail = format!("220 {nasty}");
    let mut c = cx();
    t.notice(
        &EngineNotice::OastInteraction(Box::new(r.clone())),
        Some(&fake),
        &mut c,
    );
    t.notes.insert(pid(1), format!("note{nasty}"));
    t.table.select(0);
    t.after_selection(Some(&fake));
    let rec = stored(&r, |i| {
        i.smtp = Some(SmtpDetails {
            protocol: SmtpProtocol::Smtp,
            conversation: format!("220 {nasty}\r\nEHLO a\r\n"),
        });
    });
    t.notice(
        &EngineNotice::OastRecord {
            request: fake.next.get(),
            result: Ok(Some(Box::new(rec))),
        },
        Some(&fake),
        &mut cx(),
    );
    t.health = OastHealth::Unreachable {
        since: at(22, 0, 0),
        error: format!("bad {nasty}"),
        client: true,
    };
    let a = app(t, 200, 60);
    let screen = a.screen();
    for cell in a.buffer().content() {
        for ch in cell.symbol().chars() {
            assert!(
                !ch.is_control()
                    && !matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}'..='\u{200f}' | '\u{301}'),
                "raw {ch:?} reached the buffer"
            );
        }
    }
    assert!(screen.contains("x·[2J·evil·e·"), "{screen}");
    assert!(screen.contains("\\u{202e}"), "viewer escapes:\n{screen}");
    assert_screen!(a, "oracle_hostile");
}

#[test]
fn snapshot_status_bar_indicator_and_hit_toast() {
    for (w, h) in [(80, 24), (60, 16)] {
        let mut a = App::sized(w, h);
        a.state.oast = OastHealth::Ok;
        a.state.oast_away = None;
        for r in rows().into_iter().take(3) {
            a.notice(EngineNotice::OastInteraction(Box::new(r)));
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
    a.notice(EngineNotice::OastConsent {
        server: "https://oast.fun".into(),
    });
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
    // The lens context line keeps the marker in its short form (QA-2758).
    assert!(a.screen().contains("! http"), "{}", a.screen());
    assert_screen!(a, "oracle_plain_http");
    a.notice(EngineNotice::OastConsent {
        server: "http://oracle.example:8080".into(),
    });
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
        let both = (header.contains("! http") || header.contains("!http"))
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
    // Both markers named outrank the button (§12.1): at 80 `[ Retry ]`
    // does not fit beside them even tightened (38 cells, 37 free; the
    // crumb's click still retries).
    let line = at80("insecure unreachable");
    assert!(line.contains("! http ! no cert ✗ unreachable"), "{line}");
    // Where the tightened markers buy the room (96 columns) the server
    // name and `[ Retry ]` stay beside both markers.
    let wide = app(insecure_down(), 96, 30);
    let line = wide
        .screen()
        .lines()
        .nth(wide.below_bar(1))
        .unwrap_or_default()
        .to_owned();
    assert!(
        line.contains("oast.invalid:9 !http !no cert ✗ unreachable [ Retry ]"),
        "{line}"
    );
    // Without markers the server and `[ Retry ]` both stay at 80.
    let line = at80("unreachable");
    assert!(line.contains("oast.fun ✗ unreachable"), "{line}");
    assert!(line.contains("[ Retry"), "{line}");
    insta::assert_snapshot!("oracle_header_80_and_60", table);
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

// ---- app-level flows -----------------------------------------------------------

#[test]
fn alt_c_without_a_client_says_why_from_any_tool() {
    let mut a = App::sized(80, 24);
    a.keys("alt+c");
    assert_eq!(a.toast(), crate::engine::OAST_OFF);
    let mut a = App::sized(80, 24);
    a.state.oast = OastHealth::Starting;
    a.install(Box::new(Oracle::with_setup(setup())));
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
    a.install(Box::new(t));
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
        a.install(Box::new(ready()));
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

/// QA-28: the payload bar names Alt+C with the read-only detail focused.
#[test]
fn qa_payload_bar_names_the_key_from_the_detail_pane() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    select(&mut t, &fake, 2);
    t.act(&Action::Confirm, Some(&fake), &mut cx());
    assert_eq!(t.focus(), DETAIL);
    t.last_copied = None;
    let a = app(t, 100, 30);
    assert!(
        a.screen().contains("none yet · Alt+C copies a new one"),
        "{}",
        a.screen()
    );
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
    a.install(Box::new(Oracle::with_setup(setup())));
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
    a.install(Box::new(Oracle::with_setup(setup())));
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
    a.pump(&mut rig, Duration::from_millis(300)).await;
    assert_eq!(a.state.oast, OastHealth::Off, "Enter on open keeps it off");
    assert_eq!(focused_text(&a), typed);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The whole flow against the interactsh mock: consent, registration, copy,
/// hits, the table and the detail.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn end_to_end_with_the_interactsh_mock() {
    use crate::engine::{OastBackendChoice, OastOptions};
    use crate::testkit::RealEngine;
    use hexe_core::oast::testing::MockInteractsh;
    let mock = MockInteractsh::start(None).await;
    let mut rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
        o.oracle = Some(OastOptions {
            backend: OastBackendChoice::Interactsh(mock.config()),
            poll: hexe_core::oast::PollerConfig {
                interval: Duration::from_secs(3600),
                max_backoff: Duration::from_secs(3600),
            },
            consent: Some("https://oast.test".into()),
        });
    })
    .await;
    let mut a = App::sized(120, 40);
    a.state.oast = OastHealth::Starting;
    a.install(Box::new(Oracle::with_setup(Setup {
        server_url: "https://oast.test".into(),
        server: "oast.test".into(),
        ..setup()
    })));
    a.attach(&rig);
    a.wait_for_screen(&mut rig, "Turn on Oracle?").await;
    assert_eq!(mock.registrations(), 0, "nothing registers before consent");
    // R1: after the grace, Tab to `Turn on`, then Enter.
    a.tick(1000);
    a.keys("tab enter alt+shift+c");
    a.wait_for_screen(&mut rig, "oast.test ✓").await;
    assert_eq!(mock.registrations(), 1);
    a.keys("alt+c");
    let p = a.state.clipboard.internal().unwrap_or_default().to_owned();
    assert!(p.ends_with(".oast.test"), "{p}");
    assert!(a.screen().contains(&p), "payload bar:\n{}", a.screen());
    let (id, custom) = hexe_core::oast::Payload::parse_any(&p).unwrap_or_else(|| panic!("{p}"));
    let payload = Payload::new(
        id,
        custom.as_deref(),
        Some(ServerLocation::new("oast.test")),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(mock.dns_hit(&payload, "A"));
    assert!(mock.http_hit(&payload));
    a.keys("f5");
    a.wait_for_screen(&mut rig, "GET /ssrf?x=1").await;
    a.keys("end");
    a.wait_for_screen(&mut rig, " Response ").await;
    assert!(
        a.screen().contains("Interaction #2 · HTTP"),
        "{}",
        a.screen()
    );
    assert!(a.screen().contains("Payloads 1"), "{}", a.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- context menu (E3) ------------------------------------------------------

#[test]
fn the_menu_offers_the_copy_variants_and_every_item_is_in_the_palette() {
    use crate::menu::MenuTarget;
    let mut t = ready();
    let m = t
        .context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("menu"));
    crate::menu::tests::assert_in_palette(&m);
    assert_eq!(
        m.item(&Action::Copy).and_then(|i| i.disabled),
        Some("no interaction selected")
    );
    for c in [
        OastCmd::CopyPayload,
        OastCmd::CopyPayloadUrl,
        OastCmd::CopyPayloadCustom,
    ] {
        assert_eq!(m.item(&Action::Oast(c)).and_then(|i| i.disabled), None);
    }
    assert!(m.item(&Action::OastPollNow).is_some());
    // The Payloads view has the note item and no Poll now.
    let mut c = cx();
    t.act(&Action::Oast(OastCmd::ShowPayloads), None, &mut c);
    let m = t
        .context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("menu"));
    crate::menu::tests::assert_in_palette(&m);
    assert!(m.item(&Action::Oast(OastCmd::PayloadNote)).is_some());
    assert!(m.item(&Action::OastPollNow).is_none());
}

/// No cell of `a` holds a control, bidi, zero-width or combining char.
fn assert_no_raw_cells(a: &App, what: &str) {
    for cell in a.buffer().content() {
        for ch in cell.symbol().chars() {
            assert!(
                !ch.is_control()
                    && !matches!(
                        ch,
                        '\u{202a}'..='\u{202e}'
                            | '\u{2066}'..='\u{2069}'
                            | '\u{200b}'..='\u{200f}'
                            | '\u{61c}'
                            | '\u{feff}'
                            | '\u{301}'
                    ),
                "{what}: raw {ch:?} reached the buffer"
            );
        }
    }
}

/// QA K5: the hostile vectors beyond §14 #12 (an OSC 52 clipboard write,
/// the isolate / ALM / BOM controls, NUL, a 100k-char custom data) on
/// every surface: table, facts row, notes, both HTTP parts of the viewer,
/// the error border, the payload list, its note field and the payload bar.
/// No toast the tool raises carries any of it.
#[test]
fn qa_hostile_vectors_on_every_surface() {
    let osc52 = "\u{1b}]52;c;ZXZpbA==\u{7}";
    let bidi = "\u{2067}\u{61c}\u{200e}\u{2066}\u{feff}";
    let nasty = format!("p{osc52}q{bidi}r\0s");
    let big = format!("{nasty}{}", "A".repeat(100_000));
    let fake = Fake::default();
    let mut t = ready();
    let mut c = cx();
    let mut r = summary(
        1,
        InteractionKind::Http,
        1,
        Some(&big),
        "192.0.2.66",
        &nasty,
        at(22, 0, 0),
    );
    r.detail = big.clone();
    t.notice(
        &EngineNotice::OastInteraction(Box::new(r.clone())),
        Some(&fake),
        &mut c,
    );
    t.notes.insert(pid(1), big.clone());
    t.full.insert(pid(1), big.clone());
    t.table.select(0);
    t.after_selection(Some(&fake));
    let req = format!("GET /{nasty} HTTP/1.1\r\nHost: {nasty}\r\nX: {big}\r\n\r\n");
    let rec = stored(&r, |i| {
        i.http = Some(HttpDetails {
            protocol: HttpProtocol::Http,
            request: HttpMessage::request(req.into_bytes()),
            response: Some(HttpMessage::response(
                format!("HTTP/1.1 200 OK\r\nServer: {nasty}\r\n\r\n{big}").into_bytes(),
            )),
        });
    });
    t.notice(
        &EngineNotice::OastRecord {
            request: fake.next.get(),
            result: Ok(Some(Box::new(rec))),
        },
        Some(&fake),
        &mut c,
    );
    t.health = OastHealth::Unreachable {
        since: at(22, 0, 0),
        error: big.clone(),
        client: true,
    };
    t.last_copied = Some(big.clone());
    for text in toasts(&mut c) {
        assert!(!text.contains("ZXZpbA"), "toast {text:?}");
    }
    let mut a = app(t, 200, 60);
    assert_no_raw_cells(&a, "interactions");
    assert!(a.screen().contains("p·]52;c;ZXZpbA==·q"), "{}", a.screen());
    // The detail pane, response part.
    a.act(Action::FocusNext);
    a.act(Action::Oast(OastCmd::ViewNext));
    a.state.dirty = true;
    a.settle();
    assert!(a.screen().contains(" Response "), "{}", a.screen());
    assert_no_raw_cells(&a, "response");
    assert!(!a.toast().contains("ZXZpbA"), "{}", a.toast());

    // The payload list: a hostile note, the note field, the payload bar.
    let mut t = loaded(&fake);
    t.view = View::Payloads;
    t.payloads.rows = summaries(&[(1, None, None, 1)])
        .into_iter()
        .map(|mut s| {
            s.record.note = Some(big.clone());
            s
        })
        .collect();
    t.payloads.loaded = true;
    t.last_copied = Some(big.clone());
    t.field = Some(Field {
        kind: FieldKind::Note(pid(1)),
        text: big.as_str().into(),
    });
    for (w, h) in [(200, 60), (60, 16)] {
        let mut t2 = loaded(&fake);
        t2.view = View::Payloads;
        t2.payloads.rows.clone_from(&t.payloads.rows);
        t2.payloads.loaded = true;
        t2.last_copied.clone_from(&t.last_copied);
        t2.field.clone_from(&t.field);
        let a = app(t2, w, h);
        assert_no_raw_cells(&a, "payloads");
    }
}

/// QA K5: a pasted note keeps no control characters, and the field caps
/// what a 100k paste brings in.
#[test]
fn qa_note_field_drops_controls_and_caps_a_huge_paste() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    let mut c = cx();
    t.act(&Action::Oast(OastCmd::ShowPayloads), Some(&fake), &mut c);
    t.act(&Action::Oast(OastCmd::PayloadNote), Some(&fake), &mut c);
    let paste = format!("a\u{1b}]52;c;x\u{7}\0b{}", "z".repeat(100_000));
    t.act(&Action::Paste(paste), Some(&fake), &mut c);
    let text = t.field.as_ref().map(|f| f.text.clone()).unwrap_or_default();
    assert!(!text.chars().any(char::is_control), "{text:?}");
    assert!(text.chars().count() <= MAX_NOTE, "{}", text.len());
}

/// QA-111: the payload list holds the newest 500 payloads; an interaction
/// on an older one (an early request of a 3,000-request Ritual attack)
/// still shows its note: the tool looks the payload up by id, once.
#[test]
fn qa_notes_of_payloads_older_than_the_list_resolve_by_id() {
    let fake = Fake::default();
    let mut t = ready();
    let mut c = cx();
    t.payloads.reload(Some(&fake));
    let req = fake.next.get();
    let page: Vec<(u32, Option<&str>, Option<&str>, u64)> = (1000..1500)
        .map(|n| (n, None, Some("Ritual #1"), 0))
        .collect();
    t.notice(
        &EngineNotice::OastPayloads {
            request: req,
            result: Ok(summaries(&page)),
        },
        Some(&fake),
        &mut c,
    );
    assert_eq!(t.payloads.rows.len(), 500);
    // A full page says there are older ones (not a silent `500`).
    assert_eq!(t.payloads.count_label(), "500+");
    fake.clear();
    // Hits on payload 3 (outside the page) and on one from the page.
    let hit = |seq: i64, n: u32| {
        summary(
            seq,
            InteractionKind::Dns,
            n,
            None,
            "192.0.2.53",
            "A query",
            at(22, 30, 0),
        )
    };
    for s in [hit(20, 3), hit(21, 1200)] {
        t.notice(
            &EngineNotice::OastInteraction(Box::new(s)),
            Some(&fake),
            &mut c,
        );
    }
    assert_eq!(fake.calls(), [Call::Records(vec![pid(3)])]);
    // A second hit on it while the lookup is out asks nothing more.
    t.notice(
        &EngineNotice::OastInteraction(Box::new(hit(22, 3))),
        Some(&fake),
        &mut c,
    );
    assert_eq!(fake.calls().len(), 1);
    let answer = EngineNotice::OastPayloadRecords {
        request: fake.next.get(),
        result: Ok(vec![PayloadRecord {
            payload: payload(3, None),
            created: at(22, 0, 0),
            note: Some("Ritual #1 · request 3".to_owned()),
        }]),
    };
    t.notice(&answer, Some(&fake), &mut c);
    assert_eq!(
        t.notes.get(&pid(3)).map(String::as_str),
        Some("Ritual #1 · request 3")
    );
    assert!(t.full.contains_key(&pid(3)));
    // Known now: further hits and a stale answer ask nothing.
    t.notice(
        &EngineNotice::OastInteraction(Box::new(hit(23, 3))),
        Some(&fake),
        &mut c,
    );
    t.notice(&answer, Some(&fake), &mut c);
    assert_eq!(fake.calls().len(), 1);
    // The Note column shows it.
    let a = app(t, 200, 40);
    let screen = a.screen();
    assert!(screen.contains("Ritual #1 · request 3"), "{screen}");
    assert!(screen.contains("Payloads 500+"), "{screen}");
}
/// E8: Oracle's one-line fields (custom data, payload note) use the shared
/// input: word delete back and forward, select all, the field's own cap.
#[test]
fn e8_the_field_has_the_word_keys_and_select_all() {
    let fake = Fake::default();
    let mut t = loaded(&fake);
    let mut c = cx();
    t.act(&Action::Oast(OastCmd::ShowPayloads), Some(&fake), &mut c);
    t.act(
        &Action::Oast(OastCmd::CopyPayloadCustom),
        Some(&fake),
        &mut c,
    );
    let ctrl = Mods {
        ctrl: true,
        ..Mods::NONE
    };
    let mut script: Vec<(Mods, Key)> = "one two.three"
        .chars()
        .map(|ch| (Mods::NONE, Key::Char(ch)))
        .collect();
    script.push((ctrl, Key::Backspace));
    let mut seen = Vec::new();
    let mut run = |script: &[(Mods, Key)], seen: &mut Vec<String>| {
        for (mods, key) in script {
            t.act(
                &Action::Key(KeyChord::new(*mods, *key)),
                Some(&fake),
                &mut c,
            );
        }
        seen.push(
            t.field
                .as_ref()
                .map(|f| f.text.to_string())
                .unwrap_or_default(),
        );
    };
    run(&script, &mut seen);
    run(&[(ctrl, Key::Left), (ctrl, Key::Delete)], &mut seen);
    run(
        &[(ctrl, Key::Char('a')), (Mods::NONE, Key::Char('x'))],
        &mut seen,
    );
    run(
        &[(ctrl, Key::Char('a')), (Mods::NONE, Key::Backspace)],
        &mut seen,
    );
    assert_eq!(seen, ["one two.", "one .", "x", ""]);
    // The cap is the field's own.
    t.act(&Action::Paste("y".repeat(10_000)), Some(&fake), &mut c);
    assert_eq!(
        t.field.as_ref().map(|f| f.text.chars().count()),
        Some(MAX_CUSTOM * 4)
    );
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
    let a = app(t, 80, 24);
    let screen = a.screen();
    assert!(screen.contains("Oracle stopped"), "{screen}");
    assert!(
        screen.contains("◇ example.line-oast is not loaded"),
        "{screen}"
    );
    assert_screen!(a, "oracle_provider_off");
}

/// ST5 lane C: Signals › oracle on the semantic tree (`tree.rs`, schema
/// in `docs/ux/oracle.md` §20): the chain is the pane chain in
/// every state, the snapshot, and the drawn controls are nodes.
mod oracle_tree {
    use super::*;
    use crate::dispatch::View as TreeView;
    use crate::tools::ToolView as _;

    fn view_of(t: &Oracle) -> TreeView {
        TreeView::ported(t.tree())
    }

    fn check(t: &Oracle, what: &str) {
        let v = view_of(t);
        assert_eq!(v.tree().problems(), [], "{what}: build problems");
        assert_eq!(v.chain(), t.focus_chain(), "{what}");
    }

    /// Behaviour unchanged: the tree's focus path gives the pane chain.
    #[test]
    fn the_chain_is_the_pane_chain_in_every_state() {
        let fake = Fake::default();
        let mut t = loaded(&fake);
        check(&t, "table");
        select(&mut t, &fake, 2);
        t.interaction_panes.set_focus(DETAIL);
        check(&t, "detail");
        let mut c = cx();
        t.act(&Action::Oast(OastCmd::ShowPayloads), Some(&fake), &mut c);
        check(&t, "payloads");
        t.act(
            &Action::Oast(OastCmd::CopyPayloadCustom),
            Some(&fake),
            &mut c,
        );
        check(&t, "custom field");
        check(&Oracle::default(), "off");
        check(&ready(), "no rows");
    }

    /// No Oracle action is offered to agents, except how the shown
    /// message is viewed (the message role's switch: `read`, §12) and a
    /// sort, which only reorders what the view shows (roles-tables: `read`).
    #[test]
    fn nothing_is_an_agents() {
        let fake = Fake::default();
        let mut t = loaded(&fake);
        select(&mut t, &fake, 2);
        let v = view_of(&t);
        let (mut views, mut sorts) = (0, 0);
        for n in v.tree().preorder() {
            for a in &n.actions {
                if n.role == hexe_core::tree::Role::Tab && a.name.as_str().starts_with("view.") {
                    assert_eq!(a.agent, hexe_core::tree::AgentExposure::Read, "{n:?}");
                    views += 1;
                    continue;
                }
                if matches!(
                    v.resolve(n.id, a.name.as_str()),
                    Some(Action::Oast(OastCmd::SortBy(_)))
                ) {
                    assert_eq!(a.agent, hexe_core::tree::AgentExposure::Read, "{n:?}");
                    sorts += 1;
                    continue;
                }
                // The message role's bottom bar: find is `read`.
                if crate::ui::roles::message::find::agent_readable(a.name.as_str()) {
                    continue;
                }
                assert_eq!(a.agent, hexe_core::tree::AgentExposure::Never, "{n:?}");
            }
        }
        assert!(
            views >= 2,
            "the selected interaction's view switch is in the tree"
        );
        assert!(sorts >= 2, "the sortable headings are in the tree");
    }

    /// Every verb the shown interaction's nodes offer is one Oracle takes.
    #[test]
    fn the_interaction_viewers_verbs_are_handled() {
        let fake = Fake::default();
        let mut t = loaded(&fake);
        select(&mut t, &fake, 2);
        t.panes_mut_ref().set_focus(DETAIL);
        crate::ui::roles::message::tests::verbs_are_handled(&mut t);
    }

    /// The tree with the rows loaded and an HTTP interaction shown.
    #[test]
    fn tree_snapshot() {
        let fake = Fake::default();
        let mut t = loaded(&fake);
        select(&mut t, &fake, 2);
        let v = view_of(&t);
        insta::assert_snapshot!("tree__signals__oracle", crate::tree::snapshot(v.tree()));
    }

    /// The chips, the copy button, the part tabs and the rows drawn are
    /// nodes; a chip's press is its filter.
    #[test]
    fn the_drawn_controls_are_nodes() {
        let a = http_detail_app(120, 40);
        for want in [
            Action::Oast(OastCmd::FilterKind(InteractionKind::Dns)),
            Action::Oast(OastCmd::CopyPayload),
            Action::Oast(OastCmd::ViewNext),
        ] {
            let (x, y) = a.find(|t| matches!(t, HitTarget::Button(b) if **b == want));
            assert!(a.hits().node_at(x, y).is_some(), "{want:?} is a node");
        }
        let (x, y) = a.find(|t| matches!(t, HitTarget::Row { .. }));
        assert!(a.hits().node_at(x, y).is_some(), "a row is a node");
    }
}
