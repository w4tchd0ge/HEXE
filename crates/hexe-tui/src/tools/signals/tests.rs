//! Signals view tests: the list, the selection and its panes, the verbs,
//! findings, hostile content, the tree and the snapshots. The fixtures go
//! through the engine's own join ([`hexe_core::signals::build`]).

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hexe_core::canary::sightings::Sink;
use hexe_core::canary::{Canary, CanaryHit, HitExchange};
use hexe_core::history::{EntryTimings, HistoryOutcome, HistoryRecord, HistorySummary};
use hexe_core::http::HttpMessage;
use hexe_core::matcher::TransactionId;
use hexe_core::oast::planted::{PlantedTotals, Planting};
use hexe_core::oast::responses::{LinkResponse, Opened, ResponsesView, Support};
use hexe_core::oast::{
    DnsDetails, DnsQueryType, HttpDetails, HttpProtocol, Interaction, InteractionId,
    InteractionSummary, Payload, PayloadRecord, PayloadSummary, ServerLocation, SmtpDetails,
    SmtpProtocol, StoredInteraction,
};
use hexe_core::signals::{build, Sources};

use super::actions::SignalsCmd;
use super::shown::Load;
use super::*;
use crate::dialog::Dialog;
use crate::engine::notice::OastAsk;
use crate::engine::OastHealth;
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};
use crate::testkit::{assert_screen, App};
use crate::tools::{Lifecycle as _, Modal as _};

/// 2026-10-31 00:00:00 UTC.
const DAY0: u64 = 1_793_404_800;
const TOKEN: &str = "cnry_7fQ2xZabcd";
const ID1: &str = "c58bduhe008dovpvhvugmz6kfa5g00001";

fn at(h: u64, m: u64, s: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(DAY0 + h * 3600 + m * 60 + s)
}

fn pid(n: u32) -> PayloadId {
    PayloadId::parse(&format!("c58bduhe008dovpvhvugmz6kfa5g{n:05}"))
        .unwrap_or_else(|e| panic!("{e}"))
}

fn cnry(s: &str) -> CanaryId {
    CanaryId::parse(s).unwrap_or_else(|e| panic!("{s}: {e:?}"))
}

fn cx() -> ToolCx {
    ToolCx::new(None)
}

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

fn payload(n: u32, custom: Option<&str>, note: Option<&str>, hits: u64) -> PayloadSummary {
    PayloadSummary {
        record: PayloadRecord {
            payload: Payload::new(pid(n), custom, Some(ServerLocation::new("oast.fun")))
                .unwrap_or_else(|e| panic!("{e}")),
            created: at(22, 20, u64::from(n)),
            note: note.map(str::to_owned),
        },
        hits,
    }
}

fn call(seq: i64, kind: InteractionKind, n: u32, ip: &str, t: SystemTime) -> InteractionSummary {
    InteractionSummary {
        no_server_time: false,
        seq: OastSeq(seq),
        id: InteractionId::new(format!("i{seq}")),
        kind,
        payload_id: pid(n),
        custom_data: None,
        client_ip: ip.parse::<IpAddr>().unwrap_or_else(|e| panic!("{e}")),
        client_port: 51544,
        server_at: t,
        received_at: t,
        server: Some(ServerLocation::new("oast.fun")),
        detail: "A query".to_owned(),
    }
}

fn planting(n: u32, entry: i64, path: &str, t: SystemTime) -> Planting {
    Planting {
        payload: pid(n),
        entry: HistoryId(entry),
        source: ToolSource::Recast,
        method: "POST".into(),
        host: "shop.test".into(),
        path: path.into(),
        at: t,
        span: 70..103,
        refused: false,
    }
}

fn found(side: Side, txn: i64, form: usize, label: &str) -> CanaryHit {
    CanaryHit {
        canary: cnry(TOKEN),
        txn: TransactionId(txn),
        source: ToolSource::Proxy,
        side,
        form_index: form,
        form_label: label.to_owned(),
        byte_range: 14..29,
        exchange: HitExchange {
            method: "GET".into(),
            host: "shop.test".into(),
            path: "/search?q=x".into(),
            seen: Some(at(22, 2, 15)),
            started: None,
        },
    }
}

fn seen_in_dom(n: u64) -> Sighting {
    Sighting {
        n,
        canary: cnry(TOKEN),
        sink: Sink::InnerHtml,
        url: "https://shop.test/profile".into(),
        frame_url: "https://shop.test/profile".into(),
        snippet: format!("<div class=\"bio\">{TOKEN}</div>"),
        stack: "at render (https://shop.test/app.js:12:5)".into(),
        when_ms: 1_793_484_136_000,
        seen_ms: 1_793_484_136_000,
        last_ms: 1_793_484_136_000,
        count: 1,
        page: Some(231),
    }
}

/// Three tokens waiting: a payload in a request, one never seen, a canary.
fn waiting() -> Sources {
    let mut canary = Canary::new(cnry(TOKEN), "admin-id");
    canary.oast = None;
    Sources {
        canaries: vec![canary],
        payloads: vec![
            payload(1, Some("ssrf1"), Some("Copied"), 0),
            payload(4, None, Some("Copied"), 0),
        ],
        plantings: HashMap::from([(pid(1), vec![planting(1, 212, "/api/import", at(22, 21, 7))])]),
        links: PlantedTotals {
            dropped: 0,
            since: Some(at(0, 0, 0)),
        },
        ..Sources::default()
    }
}

/// `waiting()` after the payload called back: a DNS lookup, then HTTP.
fn first_hit() -> Sources {
    Sources {
        interactions: vec![
            call(11, InteractionKind::Dns, 1, "192.0.2.53", at(22, 23, 31)),
            call(12, InteractionKind::Http, 1, "203.0.113.7", at(22, 23, 32)),
        ],
        ..waiting()
    }
}

/// `first_hit()` and the canary back in six responses and once in the DOM.
fn many() -> Sources {
    let mut canary_hits = vec![found(Side::Request, 204, 0, "raw")];
    canary_hits.extend((0..6).map(|i| found(Side::Response, 231 + i, 4, "base64")));
    Sources {
        canary_hits,
        sightings: vec![seen_in_dom(1)],
        ..first_hit()
    }
}

/// The view over `sources`, Oracle on, the panes loaded.
fn view(sources: Sources) -> Signals {
    let mut t = Signals::with_setup(Setup {
        configured: true,
        server_url: "https://oast.fun".into(),
        server: "oast.fun".into(),
        poll_secs: 5,
        plain_http: false,
        no_cert_check: false,
    });
    t.oracle.health = OastHealth::Ok;
    t.oracle.last_ok = Some(at(22, 23, 32));
    t.clock = Some(at(23, 0, 0));
    t.take(build(sources), &cx());
    answer(&mut t);
    t
}

/// Answers both panes' loads, as the engine would.
fn answer(t: &mut Signals) {
    for shown in [&mut t.planted, &mut t.back] {
        match shown.subject.clone() {
            Subject::Exchange { entry, side, .. } if shown.load != Load::Ready => {
                shown.take_record(Box::new(record(entry, side == Side::Response)));
            }
            Subject::Callback(seq) if shown.load != Load::Ready => {
                shown.take_callback(&stored(seq));
            }
            _ => {}
        }
    }
}

const IMPORT: &str = "POST /api/import HTTP/1.1\r\nHost: shop.test\r\n\r\n{\"url\":\"http://ssrf1.";

/// History row `entry`: the import request, or a response with the token.
fn record(entry: HistoryId, canary: bool) -> HistoryRecord {
    let (request, response) = if canary {
        (
            format!("GET /search?q={TOKEN} HTTP/1.1\r\nHost: shop.test\r\n\r\n"),
            format!("HTTP/1.1 200 {TOKEN}\r\nContent-Length: 2\r\n\r\nok"),
        )
    } else {
        (
            format!("{IMPORT}{ID1}.oast.fun/x\"}}"),
            "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n".to_owned(),
        )
    };
    HistoryRecord {
        summary: HistorySummary {
            id: entry,
            source: ToolSource::Recast,
            exchange_id: None,
            started: at(22, 21, 7),
            completed: None,
            timings: EntryTimings::default(),
            client_addr: None,
            scheme: hexe_core::net::Scheme::Http,
            host: "shop.test".into(),
            port: 80,
            method: "POST".into(),
            url: "/api/import".into(),
            http_version: None,
            status: Some(202),
            request_len: 0,
            response_len: None,
            mime: None,
            media_type: None,
            title: None,
            has_params: true,
            tls: false,
            outcome: HistoryOutcome::Completed,
            error: None,
            request_truncated: false,
            response_truncated: false,
            oversize: false,
            comment: None,
            highlight: None,
            uuid: None,
            parent_id: None,
            origin_ref: None,
            session_id: None,
            listener_port: None,
            rewritten_by: None,
            wire: Default::default(),
            tags: Vec::new(),
        },
        request: HttpMessage::request(request.into_bytes()),
        response: Some(HttpMessage::response(response.into_bytes())),
        request_original: None,
    }
}

const HTTP_REQ: &[u8] = b"GET /x HTTP/1.1\r\nHost: ssrf1.c58bduhe008dovpvhvugmz6kfa5g00001.oast.fun\r\nUser-Agent: curl/8.5.0\r\nAccept: */*\r\n\r\n";
const HTTP_RESP: &[u8] =
    b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nServer: oast.fun\r\n\r\n<html><head></head><body>zaq</body></html>";
const DIG: &str =
    ";; QUESTION SECTION:\n;ssrf1.c58bduhe008dovpvhvugmz6kfa5g00001.oast.fun.\tIN\t A\n";

/// Interaction `seq`: 12 is HTTP, 13 SMTP, any other a DNS lookup.
fn stored(seq: OastSeq) -> StoredInteraction {
    let kind = match seq.0 {
        12 => InteractionKind::Http,
        13 => InteractionKind::Smtp,
        _ => InteractionKind::Dns,
    };
    StoredInteraction {
        seq,
        received_at: at(22, 23, 32),
        interaction: Interaction {
            no_server_time: false,
            id: InteractionId::new(format!("i{}", seq.0)),
            kind,
            at: at(22, 23, 32),
            client_ip: IpAddr::from([203, 0, 113, 7]),
            client_port: 51544,
            dns: (kind == InteractionKind::Dns).then(|| DnsDetails {
                qtype: DnsQueryType::A,
                raw_query: DIG.as_bytes().to_vec(),
            }),
            http: (kind == InteractionKind::Http).then(|| HttpDetails {
                protocol: HttpProtocol::Http,
                request: HttpMessage::request(HTTP_REQ.to_vec()),
                response: Some(HttpMessage::response(HTTP_RESP.to_vec())),
            }),
            smtp: (kind == InteractionKind::Smtp).then(|| SmtpDetails {
                protocol: SmtpProtocol::Smtp,
                conversation: "220 oast.fun ESMTP\r\nEHLO mail.target.test\r\n".to_owned(),
            }),
            payload_id: pid(1),
            custom_data: None,
            server: Some(ServerLocation::new("oast.fun")),
            provider: None,
        },
    }
}

/// `t` in an app at `w`x`h`, Signals active.
fn app(t: Signals, w: u16, h: u16) -> App {
    let mut a = App::sized(w, h);
    a.state.oast = t.oracle.health.clone();
    a.install(Box::new(t));
    a.state.active = ToolId::Oast.tab();
    a.state.dirty = true;
    a.settle();
    a.state.dirty = true;
    a.settle();
    a
}

/// E6: the app at `w`x`h`, an HTTP callback's request in Came back, which
/// has the keys.
pub(crate) fn http_detail_app(w: u16, h: u16) -> App {
    let mut t = view(first_hit());
    t.focus_pane(BACK);
    app(t, w, h)
}

/// E6: [`http_detail_app`] with the callback's response in the Render view,
/// showing `r`.
pub(crate) fn http_rendering_app(r: Arc<hexe_core::render::Rendered>, w: u16, h: u16) -> App {
    let mut t = view(first_hit());
    t.focus_pane(BACK);
    t.back.response = true;
    let Some(msg) = t.back.shown_response().cloned() else {
        panic!("a response");
    };
    t.render
        .show_for_test(&msg, crate::render_view::State::Ready(r));
    app(t, w, h)
}

/// Eye candy: the sample hits and, with `extra`, one more burst.
pub(crate) fn eyecandy(extra: bool) -> Signals {
    let mut s = many();
    if extra {
        let t = at(22, 24, 2);
        s.interactions
            .push(call(14, InteractionKind::Http, 4, "203.0.113.9", t));
    }
    view(s)
}

/// Gives the Signals view `tool` a hit to show (layout tests).
pub(crate) fn fill(tool: &mut dyn ToolView) {
    fill_with(tool, first_hit());
}

/// The same with a canary's returns too.
pub(crate) fn fill_many(tool: &mut dyn ToolView) {
    fill_with(tool, many());
}

fn fill_with(tool: &mut dyn ToolView, sources: Sources) {
    let t = tool.as_any_mut().and_then(|t| t.downcast_mut::<Signals>());
    if let Some(t) = t {
        t.take(build(sources), &cx());
        answer(t);
    }
}

impl Signals {
    /// The stored tokens were read, and there are none.
    pub(crate) fn set_loaded_for_test(&mut self) {
        self.take(build(Sources::default()), &cx());
    }
}

fn key(k: Key) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, k))
}

fn ids(t: &Signals) -> Vec<String> {
    t.rows
        .iter()
        .filter_map(|r| t.card_of(*r))
        .map(|c| c.name.clone())
        .collect()
}

/// Selects the row of the token named `name`.
fn select(t: &mut Signals, name: &str) {
    let i = ids(t).iter().position(|n| n == name);
    let i = i.unwrap_or_else(|| panic!("no {name} in {:?}", ids(t)));
    t.act(&Action::Signals(SignalsCmd::Pick(i)), &mut cx());
    answer(t);
}

// ---- the list and its selection ----------------------------------------------

#[test]
fn a_hit_leads_to_the_request_that_carried_the_payload() {
    let t = view(first_hit());
    assert_eq!(ids(&t)[0], "ssrf1", "the hit is on top");
    assert_eq!(
        t.planted.record().map(|r| r.summary.id),
        Some(HistoryId(212))
    );
    // The HTTP callback says more than the lookup before it.
    assert_eq!(t.back.subject, Subject::Callback(OastSeq(12)));
    assert_eq!(
        text::title(&t, PLANTED),
        "Planted · #212 · Recast · 22:21:07 UTC · only recorded request"
    );
    assert_eq!(text::title(&t, BACK), "Came back · 203.0.113.7 · +2m 25s");
}

#[test]
fn a_new_hit_is_shown_until_the_user_chooses_a_row() {
    let mut t = view(waiting());
    t.take(build(first_hit()), &cx());
    assert_eq!(t.card().map(|c| c.name.as_str()), Some("ssrf1"));
    let mut t = view(waiting());
    select(&mut t, "admin-id");
    t.take(build(first_hit()), &cx());
    assert_eq!(
        t.card().map(|c| c.name.as_str()),
        Some("admin-id"),
        "a choice is kept"
    );
}

#[test]
fn a_waiting_token_that_comes_back_stays_selected() {
    let mut t = view(waiting());
    select(&mut t, "ssrf1");
    assert!(t.shown_return().is_none());
    t.take(build(first_hit()), &cx());
    assert_eq!(t.card().map(|c| c.name.as_str()), Some("ssrf1"));
    assert!(t.shown_return().is_some());
}

#[test]
fn the_filters_narrow_the_list_and_clear() {
    let mut t = view(many());
    let mut c = cx();
    let all = t.rows.len();
    t.act(&Action::Search, &mut c);
    assert_eq!(t.focus_chain(), [Context::TextInput, Context::Oracle]);
    for ch in "IMPORT".chars() {
        t.act(&key(Key::Char(ch)), &mut c);
    }
    assert_eq!(ids(&t), ["ssrf1"], "by the request's path");
    t.act(&Action::Cancel, &mut c);
    assert_eq!(t.rows.len(), all, "Esc empties the filter first");
    assert!(t.page.typing);
    t.act(&Action::Cancel, &mut c);
    assert!(!t.page.typing);
    // A kind, then only the selected token.
    let dns = Action::Oast(OastCmd::FilterKind(InteractionKind::Dns));
    t.act(&dns, &mut c);
    assert_eq!(ids(&t), ["ssrf1"]);
    t.act(&Action::Oast(OastCmd::FilterClear), &mut c);
    select(&mut t, "admin-id");
    t.act(&Action::Oast(OastCmd::FilterPayload), &mut c);
    assert_eq!(ids(&t), ["admin-id"]);
    t.act(&Action::Oast(OastCmd::FilterClear), &mut c);
    assert_eq!(t.rows.len(), all);
}

#[test]
fn another_tool_can_ask_for_one_payload() {
    let mut t = view(first_hit());
    assert!(t.receive(&AppRequest::ShowOastPayload(pid(4)), &mut cx()));
    assert_eq!(t.rows.len(), 1);
    assert_eq!(
        t.card().map(|c| c.key.token.clone()),
        Some(Token::Payload(pid(4)))
    );
}

/// Two payloads called back; the newer hit is of the second.
fn two_called() -> Sources {
    let mut s = first_hit();
    let t = at(22, 40, 0);
    s.interactions
        .push(call(13, InteractionKind::Dns, 4, "203.0.113.9", t));
    s
}

/// Asks for hit `seq` of payload `n`, hits after 10 being new; the toasts.
fn show_hit(t: &mut Signals, n: u32, seq: i64) -> Vec<String> {
    let c = &mut cx();
    let show = AppRequest::ShowOastHit {
        payload: pid(n),
        seq: OastSeq(seq),
        after: 10,
    };
    assert!(t.receive(&show, c));
    toasts(c)
}

#[test]
fn a_hit_asked_for_is_shown_whatever_was_chosen() {
    let mut t = view(two_called());
    select(&mut t, "admin-id");
    t.focus_pane(PLANTED);
    // The filter lets it through, and stays.
    let http = Action::Oast(OastCmd::FilterKind(InteractionKind::Http));
    t.act(&http, &mut cx());
    assert!(show_hit(&mut t, 1, 11).is_empty());
    assert!(t.filtering());
    assert_eq!(
        t.card().map(|c| &c.key.token),
        Some(&Token::Payload(pid(1)))
    );
    assert_eq!(t.back.subject, Subject::Callback(OastSeq(11)));
    assert!(t.on_page() && t.goal.is_none());
    // A snapshot with a newer hit does not take it away.
    let mut more = two_called();
    more.interactions.push(call(
        14,
        InteractionKind::Dns,
        4,
        "203.0.113.9",
        at(22, 41, 0),
    ));
    t.take(build(more), &cx());
    assert_eq!(t.back.subject, Subject::Callback(OastSeq(11)));
}

/// The filter is the user's: it stays, what is shown stays, and a toast says
/// what it hides.
#[test]
fn a_filter_that_hides_the_hit_stays_and_says_so() {
    let clears = "{oast.filter.clear} clears it";
    let mut t = view(two_called());
    let http = Action::Oast(OastCmd::FilterKind(InteractionKind::Http));
    t.act(&http, &mut cx());
    let shown = t.back.subject.clone();
    assert_eq!(
        show_hit(&mut t, 4, 13),
        [format!("The filter hides 1 new hit · {clears}")]
    );
    assert_eq!(ids(&t), ["ssrf1"]);
    assert_eq!(t.back.subject, shown);
    // With one token shown alone, all of the others' new hits are hidden.
    t.act(&Action::Oast(OastCmd::FilterClear), &mut cx());
    t.show_only(Token::Payload(pid(4)), &cx());
    assert_eq!(
        show_hit(&mut t, 1, 12),
        [format!("The filter hides 2 new hits · {clears}")]
    );
    assert_eq!(t.rows.len(), 1);
    // It is said once, also when the hit comes with a later snapshot.
    let mut t = view(first_hit());
    t.act(&http, &mut cx());
    assert!(show_hit(&mut t, 4, 13).is_empty());
    t.asked_for = t.wanted();
    t.take(build(two_called()), &cx());
    let c = &mut cx();
    t.say_hidden(c);
    t.say_hidden(c);
    assert_eq!(
        toasts(c),
        [format!("The filter hides 1 new hit · {clears}")]
    );
}

/// The view was not open: its snapshot is older than the hit.
#[test]
fn a_hit_asked_for_is_shown_once_its_snapshot_is_here() {
    let mut t = view(first_hit());
    show_hit(&mut t, 4, 13);
    assert_eq!(t.wanted(), Some(pid(4)), "asked for by its id");
    // One that was on its way for another question.
    t.take(build(first_hit()), &cx());
    assert!(t.goal.is_some());
    t.asked_for = t.wanted();
    t.take(build(two_called()), &cx());
    assert_eq!(
        t.card().map(|c| &c.key.token),
        Some(&Token::Payload(pid(4)))
    );
    assert_eq!(t.back.subject, Subject::Callback(OastSeq(13)));
    assert!(t.goal.is_none());
}

#[test]
fn a_hit_asked_for_gives_way_to_the_users_choice_and_to_a_missing_hit() {
    let mut t = view(first_hit());
    show_hit(&mut t, 4, 13);
    select(&mut t, "admin-id");
    t.asked_for = t.wanted();
    t.take(build(two_called()), &cx());
    assert_eq!(t.card().map(|c| c.name.as_str()), Some("admin-id"));
    // Not stored any more: the payload's newest card, else nothing moves.
    let mut t = view(first_hit());
    show_hit(&mut t, 1, 99);
    // Asked before the question, for the same payload: not the answer.
    t.asked_for = t.wanted();
    if let Some(goal) = t.goal.as_mut() {
        goal.older = true;
    }
    t.take(build(first_hit()), &cx());
    assert!(t.goal.is_some_and(|g| !g.older));
    t.take(build(first_hit()), &cx());
    assert!(t.goal.is_none());
    assert_eq!(
        t.card().map(|c| &c.key.token),
        Some(&Token::Payload(pid(1)))
    );
}

/// The waiting line's word leads to the hit it names.
#[test]
fn the_waiting_line_leads_to_the_newest_unseen_hit() {
    use crate::shell::waiting::WaitingCmd;
    use hexe_core::waiting::{Waiting, Waits};

    let mut t = view(two_called());
    select(&mut t, "admin-id");
    let mut a = app(t, 120, 40);
    a.act(Action::SelectTab(ToolId::Recast.tab())).settle();
    a.state.waiting.counts = Waiting {
        hits: Waits::new(1, None),
        unseen: Some((pid(1), OastSeq(12))),
        ..Waiting::default()
    };
    a.act(Action::Waiting(WaitingCmd::Signals)).settle();
    assert_eq!(a.active(), ToolId::Oast);
    let shown = |a: &App| {
        let tool = a.state.tools.get(ToolId::Oast.index());
        let t = tool.and_then(|t| t.as_any()?.downcast_ref::<Signals>());
        t.map(|t| t.back.subject.clone())
    };
    assert_eq!(shown(&a), Some(Subject::Callback(OastSeq(12))));
    a.act(Action::Waiting(WaitingCmd::Back)).settle();
    assert_eq!(a.active(), ToolId::Recast);
    assert_eq!(a.state.waiting.counts.unseen, None, "seen now");
}

/// A 407 may be the target's own: the request is listed as possible, with
/// the reason, and no row or title calls it certain.
#[test]
fn a_refused_request_is_listed_with_the_reason() {
    let mut s = first_hit();
    for link in s.plantings.values_mut().flatten() {
        link.refused = true;
    }
    let mut t = view(s);
    let card = t.card().unwrap_or_else(|| panic!("a card"));
    assert_eq!(text::request(card, &t.snap), text::NOT_SURE);
    let lines = text::candidates(&t, true).join("\n");
    assert!(
        lines.contains("#212 POST shop.test/api/import · 22:21:07 UTC"),
        "{lines}"
    );
    assert!(
        lines.contains("#212: the proxy or the target refused it"),
        "{lines}"
    );
    assert!(!lines.contains("certain"), "a fresh one tells no more");
    t.act(&Action::Signals(SignalsCmd::RequestPrev), &mut cx());
    let title = text::title(&t, PLANTED);
    assert!(title.contains(text::REFUSED), "{title}");
    assert!(!title.contains(text::ONLY_RECORDED), "{title}");
}

/// The list's times are UTC like Traffic's, and say so at every width.
#[test]
fn every_time_of_day_says_that_it_is_utc() {
    let screen = app(view(many()), 80, 24).screen();
    assert!(screen.contains("▸ 22:23:32 UTC"), "{screen}");
    let screen = app(view(many()), 200, 60).screen();
    let head = screen.lines().find(|l| l.contains(" Hits "));
    assert!(head.is_some_and(|l| l.contains(" UTC ")), "{screen}");
    let day = Duration::from_secs(86_400);
    let (then, now) = (at(22, 23, 32), at(22, 23, 32) + day);
    assert_eq!(text::when(Some(then), now), "10-31 22:23 UTC");
}

#[test]
fn sorting_keeps_hits_above_what_is_waiting() {
    let mut t = view(many());
    let mut c = cx();
    let sort = Action::Oast(OastCmd::SortBy(Col::Custom));
    for _ in 0..2 {
        t.act(&sort, &mut c);
        let first_wait = t.rows.iter().position(|r| matches!(r, Row::Wait(_)));
        let last_hit = t.rows.iter().rposition(|r| matches!(r, Row::Hit(_)));
        assert!(last_hit < first_wait, "{:?}", t.rows);
    }
}

// ---- returns and requests ----------------------------------------------------

#[test]
fn a_canarys_returns_are_stepped_and_filtered() {
    let mut t = view(many());
    let mut c = cx();
    select(&mut t, "admin-id");
    assert_eq!(t.returns().len(), 7);
    let first = t.selected_return().map(|(at, _)| at);
    t.act(&Action::Signals(SignalsCmd::ReturnNext), &mut c);
    assert_ne!(t.selected_return().map(|(at, _)| at), first);
    t.act(&Action::Signals(SignalsCmd::ReturnPrev), &mut c);
    assert_eq!(t.selected_return().map(|(at, _)| at), first);
    // Without the form, what the page's DOM showed is left.
    t.act(&Action::Canary(CanaryCmd::FormToggle(5)), &mut c);
    assert_eq!(t.returns().len(), 1);
    assert!(matches!(t.back.subject, Subject::Sighting(1)));
    t.act(&Action::Canary(CanaryCmd::FormAll), &mut c);
    // Hiding the form of the return being read shows one that is left.
    t.act(&Action::Signals(SignalsCmd::ReturnPrev), &mut c);
    assert!(matches!(t.back.subject, Subject::Exchange { .. }));
    t.act(&Action::Canary(CanaryCmd::FormToggle(5)), &mut c);
    assert!(matches!(t.back.subject, Subject::Sighting(1)));
    t.act(&Action::Canary(CanaryCmd::FormAll), &mut c);
    // The source cycle ends in the browser.
    for _ in 0..SOURCES.len() {
        t.act(&Action::Canary(CanaryCmd::HitsSource), &mut c);
    }
    assert_eq!(t.returns().len(), 1);
    t.act(&Action::Canary(CanaryCmd::HitsSource), &mut c);
    assert_eq!(t.returns().len(), 7);
}

#[test]
fn a_payload_in_two_requests_keeps_both() {
    let mut s = first_hit();
    s.plantings.insert(
        pid(1),
        vec![
            planting(1, 212, "/api/import", at(22, 21, 7)),
            planting(1, 240, "/api/late", at(22, 50, 0)),
        ],
    );
    let mut t = view(s);
    // The one sent before the callback is the one it answers.
    assert_eq!(t.selected_plant(), Some(0));
    t.act(&Action::Signals(SignalsCmd::RequestNext), &mut cx());
    assert_eq!(t.selected_plant(), Some(1));
}

/// A payload sent again after it was called back: no request is named, and a
/// request stepped to is marked as later.
#[test]
fn a_request_sent_after_the_hit_is_not_shown_as_its_cause() {
    let mut s = first_hit();
    let late = planting(1, 240, "/api/late", at(22, 50, 0));
    s.plantings.insert(pid(1), vec![late]);
    let mut t = view(s);
    assert_eq!(t.selected_plant(), None);
    assert_eq!(t.planted.subject, Subject::Nothing);
    assert!(text::missing(&t, PLANTED).contains(&text::NONE_EARLIER.to_owned()));
    let src = t.finding().unwrap_or_else(|e| panic!("{e}"));
    assert!(!src.title.contains("/api/late"), "{}", src.title);
    t.act(&Action::Signals(SignalsCmd::RequestNext), &mut cx());
    answer(&mut t);
    assert!(text::title(&t, PLANTED).ends_with("sent after the hit"));
    let src = t.finding().unwrap_or_else(|e| panic!("{e}"));
    assert!(!src.title.contains("/api/late"), "{}", src.title);
}

#[test]
fn two_possible_requests_are_not_sure() {
    let mut s = first_hit();
    let two = vec![
        planting(1, 212, "/api/import", at(22, 21, 7)),
        planting(1, 213, "/api/again", at(22, 21, 9)),
    ];
    s.plantings.insert(pid(1), two);
    let t = view(s);
    assert_eq!(t.selected_plant(), None);
    assert!(text::missing(&t, PLANTED).contains(&text::NOT_SURE.to_owned()));
    let lines = text::candidates(&t, true);
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert_eq!(lines[3], text::FRESH_PAYLOAD);
    assert!(lines[1].starts_with("#213 POST shop.test/api/again"));
    assert!(lines[2].starts_with("#212 POST shop.test/api/import"));
    assert!(!crate::tree::snapshot(tree_of(&t).tree()).contains("/api/again"));
    let screen = app(t, 120, 40).screen();
    assert!(screen.contains("‹ – of 2 ›"));
    assert!(screen.contains("#213 POST shop.test/api/again"), "{screen}");
}

/// `ssrf1` sent at 21:50:00 (#212) and 22:23:20 (#213), called back once at
/// 22:23:31, which HEXE had a second later.
fn one_stands_out() -> Sources {
    let mut s = first_hit();
    let two = vec![
        planting(1, 212, "/api/import", at(21, 50, 0)),
        planting(1, 213, "/api/again", at(22, 23, 20)),
    ];
    s.plantings.insert(pid(1), two);
    let mut hit = call(12, InteractionKind::Http, 1, "203.0.113.7", at(22, 23, 32));
    hit.server_at = at(22, 23, 31);
    s.interactions = vec![hit];
    s
}

/// The one that stands out is shown as probable everywhere, never as the
/// cause; the other is one key away and can be filed.
#[test]
fn a_request_that_stands_out_is_probable_and_can_be_changed() {
    let mut t = view(one_stands_out());
    assert_eq!(t.selected_plant(), Some(1));
    let title = text::title(&t, PLANTED);
    assert!(title.contains("probably #213"), "{title}");
    assert!(!title.contains(text::ONLY_RECORDED), "{title}");
    let row = text::row(&t, t.rows[0]).map(|r| r.request);
    assert_eq!(row.as_deref(), Some("probably POST /api/again"));
    assert_eq!(
        t.card().map(text::request_host).as_deref(),
        Some("probably POST shop.test")
    );
    assert!(text::candidates(&t, true).is_empty());
    assert!(text::notes(&t).contains(&text::FRESH_PAYLOAD_SHORT.to_owned()));
    let src = t.finding().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(src.title, "HTTP callback, probably after POST /api/again");

    t.act(&Action::Signals(SignalsCmd::RequestNext), &mut cx());
    answer(&mut t);
    assert_eq!(t.selected_plant(), Some(0));
    let title = text::title(&t, PLANTED);
    assert!(title.ends_with("the hit probably leads to #213"), "{title}");
    let src = t.finding().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(src.title, "HTTP callback after POST /api/import");
    let screen = app(view(one_stands_out()), 160, 45).screen();
    assert!(screen.contains("probably #213"), "{screen}");
    assert!(screen.contains(text::FRESH_PAYLOAD_SHORT), "{screen}");
}

/// The hint stands only where the answer is not certain.
#[test]
fn a_certain_answer_has_no_hint() {
    for s in [waiting(), first_hit(), many()] {
        let mut t = view(s);
        for row in 0..t.rows.len() {
            t.act(&Action::Signals(SignalsCmd::Pick(row)), &mut cx());
            let mut lines = text::notes(&t);
            lines.extend(text::candidates(&t, true));
            assert!(!lines.iter().any(|l| l.contains("certain")), "{lines:?}");
        }
    }
}

/// A canary sent in two requests at about the same time: its echo names
/// neither, and stepping starts at the likeliest.
#[test]
fn an_echo_of_two_requests_is_not_sure() {
    let mut s = many();
    s.interactions.clear();
    s.sightings.clear();
    s.canary_hits.push(found(Side::Request, 205, 0, "raw"));
    let mut t = view(s);
    select(&mut t, "admin-id");
    assert_eq!(t.selected_plant(), None);
    assert!(text::missing(&t, PLANTED).contains(&text::NOT_SURE.to_owned()));
    let lines = text::candidates(&t, true);
    assert!(lines[1].starts_with("#205 "), "{lines:?}");
    assert!(lines[2].starts_with("#204 "), "{lines:?}");
    assert_eq!(lines.last().map(String::as_str), Some(text::FRESH_CANARY));
    t.act(&Action::Signals(SignalsCmd::RequestNext), &mut cx());
    assert_eq!(t.selected_plant(), Some(1));
    assert!(text::notes(&t).contains(&text::FRESH_CANARY_SHORT.to_owned()));
}

/// What HEXE cannot see is said where the hits are, and one request is never
/// called more than the only one recorded.
#[test]
fn the_view_says_that_it_does_not_see_everything() {
    let t = view(first_hit());
    assert!(text::notes(&t).contains(&text::OUTSIDE.to_owned()));
    assert!(text::title(&t, PLANTED).ends_with(text::ONLY_RECORDED));
    assert!(app(t, 160, 45).screen().contains(text::OUTSIDE));
    // A tool was given the payload before the hit.
    let mut s = first_hit();
    s.unlinked = hexe_core::oast::planted::Unlinked::one(pid(1), at(22, 22, 0));
    let t = view(s);
    assert_eq!(t.selected_plant(), None);
    let lines = text::candidates(&t, true);
    assert!(lines.contains(&text::NO_ROW.to_owned()), "{lines:?}");
    assert!(text::notes(&view(waiting())).is_empty());
}

/// What is being read stays when the token comes back again.
#[test]
fn a_new_return_does_not_replace_the_one_being_read() {
    let mut more = first_hit();
    let t2 = at(22, 23, 35);
    more.interactions
        .push(call(13, InteractionKind::Http, 1, "203.0.113.9", t2));
    let mut t = view(first_hit());
    t.focus_pane(BACK);
    t.take(build(more.clone()), &cx());
    assert_eq!(t.back.subject, Subject::Callback(OastSeq(12)));
    assert_eq!(t.back.load, Load::Ready, "not loaded again");
    assert!(text::title(&t, BACK).ends_with("1 newer"));
    // Nobody reads: the newest is shown.
    let mut t = view(first_hit());
    t.take(build(more), &cx());
    assert_eq!(t.back.subject, Subject::Callback(OastSeq(13)));
}

/// The payload called `last` times, 5 s apart, as the engine reads it: the
/// first 16 calls and the newest 256.
fn called(last: i64) -> Sources {
    let newest = (last - 255).max(17);
    let calls = (1..=16).chain(newest..=last).map(|n| {
        let t = at(22, 22, 0) + Duration::from_secs(5 * n.unsigned_abs());
        call(n, InteractionKind::Dns, 1, "192.0.2.53", t)
    });
    let unread = usize::try_from(newest - 17).unwrap_or_default();
    Sources {
        interactions: calls.collect(),
        unread: HashMap::from([(pid(1), (OastSeq(16), unread))]),
        ..waiting()
    }
}

/// SIGNALSR2-3: more calls than are read, one after the other.
#[test]
fn a_payload_called_all_the_time_keeps_the_return_being_read() {
    let mut t = view(called(300));
    t.focus_pane(BACK);
    let sel = t.sel.clone();
    assert_eq!(t.back.subject, Subject::Callback(OastSeq(300)));
    for last in [301, 302] {
        t.take(build(called(last)), &cx());
        assert_eq!(t.sel, sel);
        assert_eq!(t.back.subject, Subject::Callback(OastSeq(300)));
    }
    assert!(text::title(&t, BACK).ends_with("2 newer"));
}

/// The burst gets another first call: the return being read decides which
/// card is still the selected one.
#[test]
fn a_burst_under_another_key_keeps_the_return_being_read() {
    let mut t = view(first_hit());
    t.focus_pane(BACK);
    let mut s = first_hit();
    let ip = "192.0.2.53";
    s.interactions
        .insert(0, call(10, InteractionKind::Dns, 1, ip, at(22, 23, 30)));
    s.interactions
        .push(call(20, InteractionKind::Dns, 1, ip, at(22, 50, 0)));
    t.take(build(s), &cx());
    assert_eq!(t.sel.as_ref().map(|k| k.first), Some(10));
    assert_eq!(t.back.subject, Subject::Callback(OastSeq(12)));
}

/// SIGNALSR2-7: another link makes the cause unsure while its request is
/// being read. It stays until the reader leaves, and the title says it.
#[test]
fn a_request_being_read_stays_when_the_cause_changes() {
    let import = |t: &Signals| match &t.planted.subject {
        Subject::Exchange { entry, .. } => Some(entry.0),
        _ => None,
    };
    let mut t = view(first_hit());
    t.focus_pane(PLANTED);
    assert_eq!(import(&t), Some(212));
    assert!(text::title(&t, PLANTED).ends_with(text::ONLY_RECORDED));
    let more = || {
        let mut s = first_hit();
        let two = vec![
            planting(1, 212, "/api/import", at(22, 21, 7)),
            planting(1, 213, "/api/again", at(22, 22, 0)),
        ];
        s.plantings.insert(pid(1), two);
        build(s)
    };
    for _ in 0..2 {
        t.take(more(), &cx());
        assert_eq!(import(&t), Some(212));
        assert!(text::title(&t, PLANTED).ends_with(text::NOT_SURE));
    }
    t.focus_pane(BACK);
    t.take(more(), &cx());
    assert_eq!(import(&t), None);
}

/// A snapshot is shared with the engine's notice, not copied on the UI
/// thread (SIGNALSVIEW-7).
#[test]
fn a_snapshot_is_not_copied() {
    let snap = Arc::new(build(many()));
    let mut t = view(waiting());
    let request: RequestId = 7;
    t.request = Some(request);
    let result = Ok(Arc::clone(&snap));
    t.on_engine(&EngineNotice::Signals { request, result }, &mut cx());
    assert!(Arc::ptr_eq(&t.snap, &snap));
}

/// The view on screen with a real engine, its first snapshot on its way.
async fn shown_with_engine(start: Instant) -> (crate::testkit::RealEngine, Signals) {
    let rig = crate::testkit::RealEngine::start().await;
    let mut t = view(first_hit());
    t.on_show(&mut ToolCx::at(Some(rig.engine.handle()), start));
    assert!(t.request.is_some(), "it asks when shown");
    (rig, t)
}

/// Answers the snapshot asked for, `ms` after `start`.
fn reply(t: &mut Signals, cx: &mut ToolCx, error: bool) {
    let request = t.request.unwrap_or_else(|| panic!("nothing asked"));
    let result = if error {
        Err("database is locked".to_owned())
    } else {
        Ok(Arc::new(build(first_hit())))
    };
    t.on_engine(&EngineNotice::Signals { request, result }, cx);
}

/// SIGNALSVIEW-11.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_snapshot_is_asked_for_again_after_a_while() {
    let start = Instant::now();
    let (rig, mut t) = shown_with_engine(start).await;
    let when = |ms: u64| start + Duration::from_millis(ms);
    let cx = |ms: u64| ToolCx::at(Some(rig.engine.handle()), when(ms));
    reply(&mut t, &mut cx(10), true);
    assert!(text::notes(&t).iter().any(|n| n.contains("Not up to date")));
    t.on_tick(when(2_900), &mut cx(2_900));
    assert!(t.request.is_none(), "not at every tick");
    t.on_tick(when(3_100), &mut cx(3_100));
    assert!(t.request.is_some());
    reply(&mut t, &mut cx(3_110), false);
    assert_eq!(t.error, None);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// SIGNALSVIEW-12: a copy is written in the background, maybe after the
/// snapshot asked for at once was read, and no notice tells of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_and_a_note_are_looked_for_once_more() {
    let start = Instant::now();
    let (rig, mut t) = shown_with_engine(start).await;
    let when = |ms: u64| start + Duration::from_millis(ms);
    let cx = |ms: u64| ToolCx::at(Some(rig.engine.handle()), when(ms));
    reply(&mut t, &mut cx(10), false);
    t.on_tick(when(600), &mut cx(600));
    assert!(t.request.is_none(), "nothing changed");
    for (from, note) in [(1_000, false), (3_000, true)] {
        if note {
            t.act(&Action::Oast(OastCmd::PayloadNote), &mut cx(from));
            assert!(t.field.is_some());
            t.act(&Action::Confirm, &mut cx(from));
        } else {
            t.act(&Action::Oast(OastCmd::CopyPayload), &mut cx(from));
        }
        assert!(t.request.is_some(), "note {note}: at once");
        reply(&mut t, &mut cx(from + 10), false);
        t.on_tick(when(from + 600), &mut cx(from + 600));
        assert!(t.request.is_some(), "note {note}: and once more");
        reply(&mut t, &mut cx(from + 610), false);
        t.on_tick(when(from + 1_200), &mut cx(from + 1_200));
        assert!(t.request.is_none(), "note {note}: not for ever");
    }
    rig.shutdown(Duration::from_secs(3)).await;
}

/// SIGNALSR2-6: a slow snapshot is not asked for twice a second.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slow_snapshots_come_less_often() {
    let start = Instant::now();
    let (rig, mut t) = shown_with_engine(start).await;
    let when = |ms: u64| start + Duration::from_millis(ms);
    let cx = |ms: u64| ToolCx::at(Some(rig.engine.handle()), when(ms));
    reply(&mut t, &mut cx(300), false);
    t.stale = true;
    t.on_tick(when(3_200), &mut cx(3_200));
    assert!(t.request.is_none());
    t.on_tick(when(3_400), &mut cx(3_400));
    assert!(t.request.is_some());
    // Never longer than this.
    reply(&mut t, &mut cx(13_400), false);
    assert_eq!(t.refresh(), REFRESH_MAX);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// SIGNALSVIEW-16: the badge counts the user's canaries, and only up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_badge_counts_the_users_canary_hits_ever_made() {
    use crate::tools::LensData as _;
    let rig = crate::testkit::RealEngine::start().await;
    let mut cx = ToolCx::new(Some(rig.engine.handle()));
    let canaries = rig.engine.handle().canary();
    let mut t = view(waiting());
    t.on_attach(&mut cx);
    let mut row = 0;
    let mut sent = |t: &mut Signals, cx: &mut ToolCx, id: &CanaryId| {
        row += 1;
        let raw = format!("GET /?q={id} HTTP/1.1\r\n\r\n");
        let new = canaries.scan(TransactionId(row), &ToolSource::Proxy, raw.as_bytes(), None);
        assert!(new > 0);
        let summary = Box::new(record(HistoryId(row), false).summary);
        t.on_engine(&EngineNotice::HistoryAdded { summary, total: 1 }, cx);
        (t.menu_count(), u64::try_from(new).unwrap_or_default())
    };
    let scan = cnry("cnry_9fQ2xZabcd");
    let owner = hexe_core::scanner::ScanId::generate();
    canaries.add_canary(Canary::scan_owned(scan.clone(), owner));
    assert_eq!(sent(&mut t, &mut cx, &scan).0, Some(0), "a scan's own");
    let (first, second) = (cnry(TOKEN), cnry("cnry_8fQ2xZabcd"));
    canaries.add_canary(Canary::new(first.clone(), "first"));
    let (badge, one) = sent(&mut t, &mut cx, &first);
    assert_eq!(badge, Some(one));
    assert!(canaries.remove_canary(&first));
    canaries.add_canary(Canary::new(second.clone(), "second"));
    let (badge, two) = sent(&mut t, &mut cx, &second);
    assert_eq!(badge, Some(one + two), "not lowered");
    rig.shutdown(Duration::from_secs(3)).await;
}

#[test]
fn a_new_canary_is_selected_though_an_older_snapshot_comes_first() {
    let mut t = view(first_hit());
    let mut made = Canary::new(cnry("cnry_9fQ2xZabcd"), "fresh");
    made.oast = None;
    t.wish = Some((CardKey::of(Token::Canary(made.id.clone())), 1));
    t.moved = true;
    t.take(build(first_hit()), &cx());
    let mut s = first_hit();
    s.canaries.push(made);
    t.take(build(s), &cx());
    assert_eq!(t.card().map(|c| c.name.as_str()), Some("fresh"));
}

#[test]
fn a_page_cannot_write_key_names_into_a_sighting() {
    let mut s = many();
    s.sightings[0].snippet = "a · {oast.copy_payload} · b".into();
    let seen = s.sightings[0].clone();
    let mut t = view(s);
    select(&mut t, "admin-id");
    t.act(&Action::Canary(CanaryCmd::FormToggle(5)), &mut cx());
    assert!(matches!(t.back.subject, Subject::Sighting(1)));
    t.sighting = Some(seen);
    t.focus_pane(BACK);
    let screen = app(t, 200, 60).screen();
    assert!(screen.contains("a · {oast.copy_payload} · b"), "{screen}");
}

#[test]
fn a_path_stays_out_of_the_tree() {
    let mut s = first_hit();
    let p = planting(1, 212, "/reset/SECRET", at(22, 21, 7));
    s.plantings.insert(pid(1), vec![p]);
    let mut t = view(s);
    t.planted = Shown::default();
    t.sync(&cx());
    t.planted.load = Load::Gone;
    assert!(!crate::tree::snapshot(tree_of(&t).tree()).contains("SECRET"));
}

/// A row that is gone never turns into another request: the pane says so,
/// with what the link recorded.
#[test]
fn a_gone_request_is_named_and_not_replaced() {
    let mut t = view(first_hit());
    t.planted = Shown::default();
    t.sync(&cx());
    t.planted.load = Load::Gone;
    let lines = text::missing(&t, PLANTED);
    assert_eq!(lines[0], "That request is no longer in Traffic");
    assert_eq!(lines[1], "POST shop.test/api/import");
    let mut c = cx();
    t.act(&Action::ShowInTraffic, &mut c);
    assert_eq!(toasts(&mut c), ["That request no longer exists"]);
}

/// The view after `ask` was answered with a no.
fn kept_off(sources: Sources, ask: OastAsk) -> Signals {
    let mut t = view(sources);
    let mut c = cx();
    t.oracle.health = OastHealth::Starting;
    t.on_engine(&EngineNotice::OastConsent { id: 7, ask }, &mut c);
    t.on_dialog(when_free(&mut c).id, false, &mut c);
    t.on_engine(&EngineNotice::OastStatus(OastHealth::Off), &mut c);
    t
}

/// The one dialog `c` holds.
fn when_free(c: &mut ToolCx) -> Dialog {
    match c.take_requests().as_slice() {
        [AppRequest::ConfirmWhenFree(d)] => (**d).clone(),
        other => panic!("{other:?}"),
    }
}

/// After a no the empty view says which question it was, and asks it again by
/// the button and by Enter.
#[test]
fn the_empty_view_after_a_no_says_why_and_asks_again() {
    for (w, h) in [(80, 24), (60, 16)] {
        let mut a = app(kept_off(Sources::default(), OastAsk::Identity), w, h);
        // Words, wherever the lines break.
        let screen = a.screen();
        let screen = screen.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(screen.contains("Oracle is off"), "{screen}");
        assert!(screen.contains("identity was not made"), "{screen}");
        assert!(screen.contains("Nothing was sent or changed"), "{screen}");
        let (x, y) = a.find_text("[ Turn on… ]");
        a.click(x + 2, y);
        // No engine here: the action answers with why Oracle is off.
        let said = crate::tools::oracle::text::KEPT_OFF;
        // Its last words are cut at 60 columns.
        let said = said.get(..31).unwrap_or(said);
        assert!(a.screen().contains(said), "{}", a.screen());
    }
    let server = OastAsk::Server {
        server: "https://oast.fun".into(),
    };
    let screen = app(kept_off(Sources::default(), server), 80, 24).screen();
    assert!(screen.contains("oast.fun is not agreed to"), "{screen}");

    let mut t = kept_off(Sources::default(), OastAsk::Identity);
    let mut c = cx();
    t.act(&Action::Confirm, &mut c);
    t.act(&Action::Oast(OastCmd::CopyPayloadCustom), &mut c);
    assert_eq!(toasts(&mut c), [crate::tools::oracle::text::KEPT_OFF; 2]);
    // Off by configuration: nothing to ask.
    t.oracle.declined = false;
    t.act(&Action::Confirm, &mut c);
    assert!(toasts(&mut c).is_empty());
}

/// With tokens in the list the view still says that Oracle is off, and the
/// context line has the button.
#[test]
fn a_list_says_that_oracle_was_kept_off() {
    let t = kept_off(first_hit(), OastAsk::Identity);
    assert!(text::notes(&t).contains(&text::KEPT_OFF.to_owned()));
    let screen = app(t, 200, 60).screen();
    assert!(screen.contains("Turn on Oracle…"), "{screen}");
    let mut t = view(first_hit());
    t.oracle.health = OastHealth::Off;
    assert!(text::notes(&t).contains(&text::ORACLE_OFF.to_owned()));
}

/// "Old identity…" asks once more, and "Go back" asks the first question
/// again, through the view the dialogs belong to.
#[test]
fn the_identity_question_has_a_way_forth_and_back() {
    let mut t = view(Sources::default());
    let mut c = cx();
    let ask = OastAsk::Identity;
    t.on_engine(&EngineNotice::OastConsent { id: 7, ask }, &mut c);
    let first = when_free(&mut c);
    t.on_dialog_extra(first.id, 0, &mut c);
    let sure = when_free(&mut c);
    assert_eq!(sure.title, "Use the old Oracle identity?");
    t.on_dialog(sure.id, false, &mut c);
    assert_eq!(when_free(&mut c).title, first.title);
}

#[test]
fn dropped_links_are_said() {
    let mut s = waiting();
    s.links.dropped = 1_200;
    let t = view(s);
    assert_eq!(text::notes(&t), ["1200 older request links dropped"]);
    // A payload without a link may have been sent: it is not "not seen".
    let row = t.rows.iter().filter_map(|r| text::row(&t, *r));
    let words: Vec<String> = row.map(|r| r.request).collect();
    assert!(words.contains(&text::NOT_RECORDED.to_owned()), "{words:?}");
    assert!(!words.contains(&text::NOT_SEEN.to_owned()), "{words:?}");
}

// ---- verbs -------------------------------------------------------------------

#[test]
fn verbs_act_on_the_request_and_on_the_callback() {
    let mut t = view(first_hit());
    let mut c = cx();
    t.act(&Action::SendToRecast, &mut c);
    let r = c.take_requests();
    assert!(
        r.iter().any(
            |r| matches!(r, AppRequest::SendToRecast { target, .. } if target.host == "shop.test")
        ),
        "from the list, the request that planted it: {r:?}"
    );
    t.focus_pane(BACK);
    t.act(&Action::SendToRecast, &mut c);
    let r = c.take_requests();
    assert!(
        r.iter().any(|r| matches!(
            r,
            AppRequest::SendToRecastAs { target, title, .. }
                if target.host == "oast.fun" && title == "Oracle #12"
        )),
        "the callback goes to the Oracle server, never the target: {r:?}"
    );
    // A callback has no row in Traffic; the request behind it has.
    t.act(&Action::ShowInTraffic, &mut c);
    let r = c.take_requests();
    assert!(
        r.iter()
            .any(|r| matches!(r, AppRequest::ShowInTraffic { id, .. } if *id == HistoryId(212))),
        "{r:?}"
    );
}

#[test]
fn copy_again_copies_the_whole_token() {
    let mut t = view(waiting());
    let mut c = cx();
    for (name, want) in [("ssrf1", ID1), ("admin-id", TOKEN)] {
        select(&mut t, name);
        t.act(&Action::Canary(CanaryCmd::Copy), &mut c);
        let r = c.take_requests();
        assert!(
            r.iter()
                .any(|r| matches!(r, AppRequest::Copy { text, .. } if text.contains(want))),
            "{name}: {r:?}"
        );
    }
}

#[test]
fn every_kind_of_hit_makes_a_finding() {
    let mut t = view(many());
    select(&mut t, "ssrf1");
    let src = t.finding().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(src.target.host, "shop.test");
    assert!(matches!(
        &src.exchange,
        crate::tools::findings::source::SourceExchange::Paired { row: Some(r), extra }
            if *r == HistoryId(212) && extra.len() == 1
    ));
    select(&mut t, "admin-id");
    t.show_return(0, &cx());
    answer(&mut t);
    assert!(t.finding().is_ok());
    // Nothing came back: no finding.
    let mut t = view(waiting());
    select(&mut t, "ssrf1");
    assert_eq!(t.finding().err(), Some("nothing came back yet"));
}

#[test]
fn the_menu_has_the_tokens_rows_and_every_item_is_in_the_palette() {
    let mut t = view(many());
    for (name, own, other) in [
        (
            "ssrf1",
            Action::Oast(OastCmd::PayloadNote),
            Action::Canary(CanaryCmd::Rename),
        ),
        (
            "admin-id",
            Action::Canary(CanaryCmd::Rename),
            Action::Oast(OastCmd::PayloadNote),
        ),
    ] {
        select(&mut t, name);
        let m = t
            .context_menu(&MenuTarget::Keyboard)
            .unwrap_or_else(|| panic!("menu"));
        crate::menu::tests::assert_in_palette(&m);
        assert!(m.item(&own).is_some(), "{name}");
        assert!(m.item(&other).is_none(), "{name}");
        for c in [
            OastCmd::CopyPayload,
            OastCmd::CopyPayloadUrl,
            OastCmd::CopyPayloadCustom,
        ] {
            assert_eq!(m.item(&Action::Oast(c)).and_then(|i| i.disabled), None);
        }
    }
}

/// SIGNALSVIEW-17: which number hides which form, what stands behind it
/// and whether it is hidden.
#[test]
fn the_menu_names_every_form_with_its_count_and_state() {
    let mut t = view(many());
    select(&mut t, "admin-id");
    let forms = t.card().and_then(|c| c.canary.as_ref()).map(|c| {
        let names = c.forms.iter().map(|f| f.label.clone());
        names.collect::<Vec<_>>()
    });
    let forms = forms.unwrap_or_default();
    assert!(forms.len() > 4, "{forms:?}");
    let row = |t: &Signals, n: u8| {
        let m = t.context_menu(&MenuTarget::Keyboard);
        let m = m.unwrap_or_else(|| panic!("menu"));
        let item = m.item(&Action::Canary(CanaryCmd::FormToggle(n)));
        item.map(|i| i.label.clone())
    };
    for (form, n) in forms.iter().zip(1u8..=9) {
        let count = if n == 5 { 6 } else { 0 };
        let want = format!("Hide returns as {form} ({count})");
        assert_eq!(row(&t, n), Some(want));
    }
    t.act(&Action::Canary(CanaryCmd::FormToggle(5)), &mut cx());
    let want = format!("Show returns as {} (6)", forms[4]);
    assert_eq!(row(&t, 5), Some(want), "hidden, still counted");
}

// ---- the dialog --------------------------------------------------------------

#[test]
fn the_dialog_collects_what_its_token_needs() {
    let mut t = view(waiting());
    let mut c = cx();
    // Custom data: letters and digits, and Enter waits for them.
    t.act(&Action::Oast(OastCmd::CopyPayloadCustom), &mut c);
    for ch in "SSRF-2".chars() {
        t.act(&key(Key::Char(ch)), &mut c);
    }
    t.act(&key(Key::Enter), &mut c);
    assert!(t.field.is_some(), "Enter does nothing while invalid");
    t.act(&Action::Cancel, &mut c);
    assert!(t.field.is_none());
    // A payload takes a note; a canary does not.
    select(&mut t, "admin-id");
    t.act(&Action::Oast(OastCmd::PayloadNote), &mut c);
    assert!(t.field.is_none());
    assert_eq!(toasts(&mut c), ["Select a payload first"]);
    // Renaming starts from the label, and leaving by Tab says so.
    t.act(&Action::Canary(CanaryCmd::Rename), &mut c);
    assert_eq!(
        t.field.as_ref().map(|f| f.text.text().to_owned()),
        Some("admin-id".to_owned())
    );
    t.act(&Action::FocusNext, &mut c);
    assert_eq!(toasts(&mut c), ["Not renamed"]);
    // A pair field refuses what is no payload.
    t.act(&Action::Canary(CanaryCmd::Pair), &mut c);
    t.act(&Action::Paste("not a payload".into()), &mut c);
    t.act(&Action::Confirm, &mut c);
    assert_eq!(
        toasts(&mut c),
        ["Not an Oracle payload · paste its id or its host"]
    );
}

#[test]
fn every_letter_typed_into_the_dialog_is_text() {
    let mut a = app(view(waiting()), 100, 30);
    a.keys("n");
    a.type_text("nxty0ap");
    assert!(a.screen().contains("nxty0ap"), "{}", a.screen());
    assert!(a.screen().contains("New canary"), "{}", a.screen());
}

// ---- hostile content ---------------------------------------------------------

/// No cell of `a` holds a control, bidi or zero-width character.
fn assert_no_raw_cells(a: &App) {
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
                    ),
                "raw {ch:?} reached the buffer"
            );
        }
    }
}

#[test]
fn hostile_text_is_cleaned_on_every_surface() {
    let nasty = "p\u{1b}]52;c;ZXZpbA==\u{7}q\u{2067}\u{202e}r\0s";
    let big = format!("{nasty}{}", "A".repeat(100_000));
    let mut s = many();
    if let Some(p) = s.plantings.get_mut(&pid(1)).and_then(|p| p.first_mut()) {
        p.method.clone_from(&big);
        p.host.clone_from(&big);
        p.path.clone_from(&big);
    }
    for i in &mut s.interactions {
        i.detail.clone_from(&big);
        i.custom_data = Some(big.clone());
    }
    for h in &mut s.canary_hits {
        h.exchange.path.clone_from(&big);
        h.exchange.method.clone_from(&big);
    }
    for d in &mut s.sightings {
        d.url.clone_from(&big);
        d.snippet.clone_from(&big);
        d.stack.clone_from(&big);
    }
    let sighting = s.sightings[0].clone();
    for (w, h) in [(60, 16), (80, 24), (100, 30), (200, 60)] {
        for name in ["ssrf1", "admin-id"] {
            let mut t = view(s.clone());
            select(&mut t, name);
            // As after a load that found nothing: no viewer is left.
            t.planted = Shown::default();
            t.sync(&cx());
            t.planted.load = Load::Gone;
            if name == "admin-id" {
                t.back.subject = Subject::Sighting(1);
                t.sighting = Some(sighting.clone());
            }
            assert_no_raw_cells(&app(t, w, h));
        }
    }
}

// ---- the tree ----------------------------------------------------------------

fn tree_of(t: &Signals) -> crate::dispatch::View {
    crate::dispatch::View::ported(t.tree())
}

#[test]
fn the_chain_is_the_focus_chain_in_every_state() {
    let check = |t: &Signals, what: &str| {
        let v = tree_of(t);
        assert_eq!(v.tree().problems(), [], "{what}: build problems");
        assert_eq!(v.chain(), t.focus_chain(), "{what}");
    };
    check(&Signals::default(), "empty");
    check(&kept_off(Sources::default(), OastAsk::Identity), "kept off");
    let mut t = view(many());
    let mut c = cx();
    check(&t, "list");
    t.act(&Action::Search, &mut c);
    check(&t, "filter");
    t.page.typing = false;
    for pane in [PLANTED, BACK] {
        t.focus_pane(pane);
        check(&t, "pane");
        t.act(&Action::Find(crate::action::FindCmd::Open), &mut c);
        check(&t, "find field");
        t.act(&Action::Find(crate::action::FindCmd::Close), &mut c);
    }
    t.act(&Action::Canary(CanaryCmd::New), &mut c);
    check(&t, "dialog");
}

/// Nothing that changes a token or sends anything is an agent's.
/// SIGNALSVIEW-18: the list on screen says what its nodes say (the path of
/// a request alone is drawn and not in the tree, `signals.md` §10).
#[test]
fn every_row_drawn_says_what_its_node_says() {
    for (w, h) in [(80, 24), (120, 40), (200, 60)] {
        let t = view(many());
        let view = tree_of(&t);
        let tree = view.tree();
        let rows: Vec<(String, String)> = tree
            .preorder()
            .filter(|n| n.role == hexe_core::tree::Role::ListItem)
            .map(|n| {
                let value = n.value.as_ref().map_or("", |v| v.text.as_str());
                (n.label.text.clone(), value.to_owned())
            })
            .collect();
        assert_eq!(rows.len(), t.rows.len());
        let mut a = app(t, w, h);
        a.state.rail.width = Some(40);
        a.state.dirty = true;
        let screen = a.settle().screen();
        let lines: Vec<&str> = screen.lines().collect();
        let headed = lines.iter().any(|l| {
            let mut words = l.split_whitespace();
            words.next() == Some("Hits") && words.next().is_some_and(|w| w.starts_with("UTC"))
        });
        for (name, value) in rows {
            let name: String = name.chars().take(8).collect();
            let value = value.strip_prefix("waiting ").unwrap_or(&value);
            // Where the list has a heading, it says `UTC` once for all rows.
            let value = match value.strip_suffix(" UTC") {
                Some(rest) if headed => rest,
                _ => value,
            };
            // A hit has its name on the line below on the left bar.
            let drawn = lines.iter().enumerate().any(|(i, l)| {
                let under = lines.get(i + 1).copied().unwrap_or_default();
                value.split_whitespace().all(|word| {
                    // A long address gives way in the panel.
                    l.contains(word) || (l.contains('…') && l.contains(&word[..word.len().min(6)]))
                }) && (l.contains(&name) || under.contains(&name))
            });
            assert!(drawn, "{w}x{h}: {name} = {value}\n{screen}");
        }
    }
}

#[test]
fn agents_can_only_read() {
    use hexe_core::tree::AgentExposure;
    let v = tree_of(&view(many()));
    for n in v.tree().preorder() {
        for a in &n.actions {
            // `graph.pivot_open` is the message role's own, in every tool:
            // it opens a menu and changes nothing.
            let view = a.name.as_str().starts_with("view.")
                || a.name.as_str() == "graph.pivot_open"
                || crate::ui::roles::message::find::agent_readable(a.name.as_str());
            if !view {
                assert_eq!(a.agent, AgentExposure::Never, "{n:?}");
            }
        }
    }
}

#[test]
fn a_press_in_a_pane_acts_on_that_pane() {
    // Both panes show a request: the second one's `hex` is its own.
    let mut a = http_detail_app(200, 60);
    let hexes: Vec<(u16, u16)> = a
        .hits()
        .regions()
        .iter()
        .filter(|(_, t)| {
            matches!(a.hits().lower(t), HitTarget::Button(b)
                if matches!(&**b, Action::Signals(SignalsCmd::InPane { pane: BACK, action })
                    if matches!(**action, Action::MessageView { .. })))
        })
        .map(|(r, _)| (r.x, r.y))
        .collect();
    assert!(hexes.len() >= 2, "{hexes:?}\n{}", a.screen());
    let before = a.screen();
    let left = |s: &str| -> Vec<String> {
        let rows = s.lines().skip(4).take(6);
        rows.map(|l| l.chars().take(110).collect()).collect()
    };
    let (x, y) = *hexes.last().unwrap_or(&(0, 0));
    a.click(x + 1, y);
    assert_eq!(left(&before), left(&a.screen()), "Planted is as it was");
    assert_ne!(before, a.screen(), "Came back changed");
}

#[test]
fn tree_snapshot() {
    let v = tree_of(&view(many()));
    insta::assert_snapshot!("tree__signals", crate::tree::snapshot(v.tree()));
    let mut t = view(many());
    select(&mut t, "admin-id");
    t.sighting = Some(seen_in_dom(1));
    let v = tree_of(&t);
    insta::assert_snapshot!("tree__signals__canary", crate::tree::snapshot(v.tree()));
}

/// Every verb the shown messages' nodes offer is one the view takes.
#[test]
fn the_message_viewers_verbs_are_handled() {
    for pane in [PLANTED, BACK] {
        let mut t = view(first_hit());
        t.focus_pane(pane);
        crate::ui::roles::message::tests::verbs_are_handled(&mut t);
    }
}

// ---- the app -----------------------------------------------------------------

#[test]
fn tab_walks_the_list_and_both_messages() {
    let mut t = view(first_hit());
    assert_eq!(t.focused_title(), "List");
    t.focus_next();
    assert_eq!(t.focused_title(), "Planted");
    t.focus_next();
    assert_eq!(t.focused_title(), "Came back");
    t.focus_prev();
    t.focus_prev();
    assert_eq!(t.focused_title(), "List");
}

#[test]
fn a_click_on_a_row_selects_it() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut a = app(view(many()), w, h);
        let (x, y) = a.find_text("admin-id");
        a.click(x, y);
        assert!(a.screen().contains("of 7 ›"), "{w}x{h}:\n{}", a.screen());
    }
}

#[test]
fn snapshots() {
    type Make = fn() -> Sources;
    let states: [(&str, Make); 4] = [
        ("signals_empty", Sources::default),
        ("signals_waiting", waiting),
        ("signals_first_hit", first_hit),
        ("signals_many", many),
    ];
    for (name, make) in states {
        for (w, h) in [(80, 24), (100, 30), (120, 40), (200, 60)] {
            let a = app(view(make()), w, h);
            assert_screen!(a, name);
        }
    }
}

#[test]
fn snapshot_oracle_off_and_dialog() {
    let mut t = view(Sources::default());
    t.oracle.health = OastHealth::Off;
    assert_screen!(app(t, 80, 24), "signals_oracle_off");
    let mut a = app(view(waiting()), 80, 24);
    a.act(Action::Canary(CanaryCmd::New));
    assert_screen!(a, "signals_new_canary");
}

// ---- a link's response (K10) -------------------------------------------------

/// Gives the view a responses snapshot reporting `support`.
fn with_support(t: &mut Signals, support: Option<Support>) {
    t.responses = Arc::new(ResponsesView {
        support,
        ..ResponsesView::default()
    });
}

/// `view(first_hit())` with payload `ssrf1` selected, `support` reported,
/// and `{oast.edit_response}` acted on `cx`.
fn open_response(support: Option<Support>, cx: &mut ToolCx) -> Signals {
    let mut t = view(first_hit());
    select(&mut t, "ssrf1");
    with_support(&mut t, support);
    t.act(&Action::Oast(OastCmd::EditResponse), cx);
    t
}

#[test]
fn editing_a_links_response_opens_a_modal_form() {
    let t = open_response(Some(Support::Yes), &mut cx());
    assert!(t.response.is_some());
    assert!(t.modal_open());
    assert_eq!(t.focus_chain(), vec![Context::TextInput, Context::Oracle]);
}

#[test]
fn a_server_without_the_feature_says_from_which_version() {
    let mut cx = cx();
    let t = open_response(Some(Support::Missing), &mut cx);
    assert!(t.response.is_none());
    let said = toasts(&mut cx);
    assert!(
        said.iter().any(|m| m.contains("from version 0.4.3")),
        "{said:?}"
    );
}

#[test]
fn a_server_that_has_not_answered_cannot_edit_yet() {
    let mut cx = cx();
    let t = open_response(None, &mut cx);
    assert!(t.response.is_none());
    assert!(toasts(&mut cx).iter().any(|m| m.contains("not said yet")));
}

#[test]
fn a_canary_has_no_response_to_edit() {
    let mut t = view(waiting());
    select(&mut t, "admin-id");
    with_support(&mut t, Some(Support::Yes));
    let mut cx = cx();
    t.act(&Action::Oast(OastCmd::EditResponse), &mut cx);
    assert!(t.response.is_none());
    assert!(toasts(&mut cx)
        .iter()
        .any(|m| m.contains("Only an Oracle payload")));
}

#[test]
fn esc_closes_the_response_form() {
    let mut t = open_response(Some(Support::Yes), &mut cx());
    t.act(&Action::Cancel, &mut cx());
    assert!(t.response.is_none());
}

#[test]
fn the_response_form_at_80x24() {
    let t = open_response(Some(Support::Yes), &mut cx());
    assert_screen!(app(t, 80, 24), "response_form");
}

#[test]
fn the_response_form_tree() {
    let t = open_response(Some(Support::Yes), &mut cx());
    let v = tree_of(&t);
    assert_eq!(v.tree().problems(), [], "build problems");
    insta::assert_snapshot!("tree__signals__response", crate::tree::snapshot(v.tree()));
}

#[test]
fn the_tree_hides_header_values_and_the_body() {
    let mut t = view(first_hit());
    select(&mut t, "ssrf1");
    with_support(&mut t, Some(Support::Yes));
    let secret =
        LinkResponse::from_text("200", b"X-Secret: topsecret-value", b"HIDDENBODY").expect("valid");
    let opened = Opened {
        rev: 0,
        wanted: Some(Arc::new(secret)),
        theirs: None,
    };
    t.response = Some(super::response::Form::open(
        pid(1),
        "x.oast.fun".to_owned(),
        opened,
    ));
    let snap = crate::tree::snapshot(tree_of(&t).tree());
    assert!(
        !snap.contains("topsecret-value"),
        "header value in tree:\n{snap}"
    );
    assert!(!snap.contains("HIDDENBODY"), "body in tree:\n{snap}");
    assert!(snap.contains("X-Secret"), "header name missing:\n{snap}");
}

#[test]
fn a_custom_response_marks_the_payload_in_the_list() {
    use hexe_core::oast::responses::{LinkState, Phase};
    let mut t = view(first_hit());
    let mut links = HashMap::new();
    links.insert(
        pid(1),
        LinkState {
            rev: 1,
            wanted: Some(302),
            live: Some(302),
            phase: Phase::Live(at(22, 23, 32)),
            shared: false,
        },
    );
    t.responses = Arc::new(ResponsesView {
        support: Some(Support::Yes),
        links,
        ..ResponsesView::default()
    });
    let snap = crate::tree::snapshot(tree_of(&t).tree());
    assert!(snap.contains("[302]"), "no mark in the list:\n{snap}");
}
