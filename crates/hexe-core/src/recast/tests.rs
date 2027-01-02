#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, SystemTime};

use super::engine::prepare_request;
use super::*;
use crate::http::HttpMessage;
use crate::net::{Protocol, Scheme, Target};

fn target() -> Target {
    Target::new(Scheme::Https, "a.example", 443)
}

fn req(path: &str) -> HttpMessage {
    HttpMessage::request(format!("GET {path} HTTP/1.1\r\nHost: a.example\r\n\r\n"))
}

fn item(path: &str, status: u16) -> HistoryItem {
    let mut i = HistoryItem::new(SystemTime::UNIX_EPOCH, target(), req(path));
    i.response = Some(HttpMessage::response(format!(
        "HTTP/1.1 {status} X\r\nContent-Length: 0\r\n\r\n"
    )));
    i
}

/// Simulates a completed send of the shown request.
fn sent(tab: &mut RecastTab, n: u64, status: u16) {
    let spec = tab.begin_send(SendId(n)).unwrap();
    let path = String::from_utf8_lossy(spec.request.path().unwrap()).into_owned();
    assert!(tab.finish_send(SendId(n), Some(item(&path, status))));
}

// ---- tab -------------------------------------------------------------------

#[test]
fn auto_title_and_rename() {
    let mut tab = RecastTab::from_message(req("/api/users?id=1"), target());
    assert_eq!(tab.title(), "GET /api/users");
    tab.rename(Some("  login  ".into()));
    assert_eq!(tab.title(), "login");
    assert!(tab.has_custom_title());
    tab.rename(Some("   ".into()));
    assert_eq!(tab.title(), "GET /api/users");
    let long = format!("/{}", "x".repeat(100));
    let tab = RecastTab::from_message(req(&long), target());
    assert_eq!(tab.title().chars().count(), 40);
    assert!(tab.title().ends_with('…'));
    assert_eq!(RecastTab::blank().title(), "New request");
    let ctl = RecastTab::from_message(HttpMessage::request("GET /a\tb HTTP/1.1\r\n\r\n"), target());
    assert_eq!(ctl.title(), "GET /a b");
}

#[test]
fn from_message_is_idle_and_preloaded() {
    let tab = RecastTab::from_message(req("/x"), target());
    assert!(!tab.is_sending());
    assert!(tab.history().is_empty());
    assert_eq!(tab.request(), &req("/x"));
    assert_eq!(tab.response(), None);
    assert_eq!(tab.target(), Some(&target()));
    assert_eq!(tab.options(), &TabOptions::default());
    // B7: a new tab fixes `Content-Length` on cast unless switched off.
    assert!(tab.options().update_content_length);
    assert_eq!(tab.options().follow_redirects, RedirectPolicy::Never);
}

#[test]
fn response_message_is_coerced_to_request() {
    let tab = RecastTab::from_message(HttpMessage::detect("HTTP/1.1 x"), target());
    assert_eq!(tab.request().kind(), crate::http::MessageKind::Request);
}

#[test]
fn send_moves_view_to_new_entry() {
    let mut tab = RecastTab::from_message(req("/a"), target());
    sent(&mut tab, 1, 200);
    assert_eq!(tab.view(), HistoryView::Entry(0));
    assert!(!tab.has_draft());
    assert_eq!(tab.response().unwrap().status_code(), Some(200));
    sent(&mut tab, 2, 201);
    assert_eq!(tab.view(), HistoryView::Entry(1));
    assert_eq!(tab.history().len(), 2);
}

#[test]
fn history_navigation() {
    let mut tab = RecastTab::from_message(req("/a"), target());
    assert_eq!(tab.history_prev(), HistoryNav::AtOldest);
    assert_eq!(tab.history_next(), HistoryNav::AtNewest);
    sent(&mut tab, 1, 200);
    tab.set_request(req("/b"));
    sent(&mut tab, 2, 201);
    tab.set_request(req("/c"));
    sent(&mut tab, 3, 202);
    assert_eq!(tab.view(), HistoryView::Entry(2));
    assert_eq!(tab.history_next(), HistoryNav::AtNewest);
    assert_eq!(tab.history_prev(), HistoryNav::Moved(HistoryView::Entry(1)));
    assert_eq!(tab.request(), &req("/b"));
    assert_eq!(tab.response().unwrap().status_code(), Some(201));
    assert_eq!(tab.history_prev(), HistoryNav::Moved(HistoryView::Entry(0)));
    assert_eq!(tab.history_prev(), HistoryNav::AtOldest);
    assert_eq!(tab.history_next(), HistoryNav::Moved(HistoryView::Entry(1)));
    assert_eq!(tab.history_next(), HistoryNav::Moved(HistoryView::Entry(2)));
    assert_eq!(tab.history_next(), HistoryNav::AtNewest);
    assert!(tab.show(Some(0)));
    assert!(!tab.show(Some(9)));
    assert_eq!(tab.view(), HistoryView::Entry(0));
}

#[test]
fn edit_on_old_entry_forks_a_draft() {
    let mut tab = RecastTab::from_message(req("/a"), target());
    sent(&mut tab, 1, 200);
    tab.set_request(req("/b"));
    sent(&mut tab, 2, 201);
    tab.history_prev();
    assert_eq!(tab.view(), HistoryView::Entry(0));
    let out = tab.set_request(req("/a-edited"));
    assert_eq!(out, EditOutcome::Forked { from: 0 });
    assert_eq!(tab.view(), HistoryView::Draft);
    assert!(tab.has_draft());
    assert_eq!(tab.request(), &req("/a-edited"));
    // The forked entry's response stays visible next to the new draft.
    assert_eq!(tab.response().unwrap().status_code(), Some(200));
    // History is untouched.
    assert_eq!(tab.history()[0].request, req("/a"));
    assert_eq!(tab.history().len(), 2);
    // Back from the draft reaches the newest entry; forward returns to it.
    assert_eq!(tab.history_prev(), HistoryNav::Moved(HistoryView::Entry(1)));
    assert_eq!(tab.history_next(), HistoryNav::Moved(HistoryView::Draft));
    assert_eq!(tab.request(), &req("/a-edited"));
    assert_eq!(tab.set_request(req("/z")), EditOutcome::Edited);
}

#[test]
fn response_item_follows_the_shown_response() {
    let mut tab = RecastTab::from_message(req("/a"), target());
    assert_eq!(tab.response_item(), None, "nothing sent yet");
    sent(&mut tab, 1, 200);
    assert_eq!(tab.response_item().map(|h| &h.request), Some(&req("/a")));
    // Editing the shown entry forks; the draft's response is entry 0's.
    tab.set_request(req("/a-edited"));
    assert_eq!(tab.response_item().map(|h| &h.request), Some(&req("/a")));
    sent(&mut tab, 2, 201);
    tab.history_prev();
    tab.set_request(req("/fork"));
    assert_eq!(tab.response_item().map(|h| &h.request), Some(&req("/a")));
    // A duplicate's response came from nowhere recorded.
    tab.history_next();
    let dup = tab.duplicate();
    assert!(dup.response().is_some());
    assert_eq!(dup.response_item(), None);
    // Survives a save and a load; a dangling index is dropped.
    let json = serde_json::to_string(&tab).unwrap();
    let back: RecastTab = serde_json::from_str(&json).unwrap();
    assert_eq!(back.response_item(), tab.response_item());
    let json = json.replace("\"response_from\":0", "\"response_from\":9");
    let back: RecastTab = serde_json::from_str(&json).unwrap();
    assert_eq!(back.response_item(), None);
}

#[test]
fn final_exchange_is_the_last_hop() {
    let mut it = item("/start", 302);
    let (t, r, resp) = it.final_exchange();
    assert_eq!((t, r), (&target(), &req("/start")));
    assert_eq!(resp.and_then(HttpMessage::status_code), Some(302));
    let hop_target = Target::new(Scheme::Http, "b.example", 80);
    it.redirects.push(Hop {
        target: hop_target.clone(),
        request: req("/end"),
        response: HttpMessage::response("HTTP/1.1 200 OK\r\n\r\n"),
        timings: SendTimings::default(),
        protocol: None,
        response_truncated: false,
        response_not_kept: None,
        unhooked: None,
        written: None,
    });
    let (t, r, resp) = it.final_exchange();
    assert_eq!((t, r), (&hop_target, &req("/end")));
    assert_eq!(resp.and_then(HttpMessage::status_code), Some(200));
}

#[test]
fn edits_during_flight_keep_the_view() {
    let mut tab = RecastTab::from_message(req("/a"), target());
    tab.begin_send(SendId(1)).unwrap();
    tab.set_request(req("/typing"));
    assert!(tab.finish_send(SendId(1), Some(item("/a", 200))));
    assert_eq!(tab.view(), HistoryView::Draft);
    assert!(tab.has_draft());
    assert_eq!(tab.request(), &req("/typing"));
    assert_eq!(tab.history().len(), 1);
}

#[test]
fn in_flight_rules() {
    let mut tab = RecastTab::from_message(req("/a"), target());
    assert!(!tab.cancel_send());
    tab.begin_send(SendId(7)).unwrap();
    assert!(tab.is_sending());
    assert_eq!(tab.sending(), Some(SendId(7)));
    assert!(matches!(
        tab.begin_send(SendId(8)),
        Err(RecastError::AlreadySending(_))
    ));
    assert!(!tab.finish_send(SendId(99), None), "stale id ignored");
    assert!(tab.is_sending());
    assert!(tab.cancel_send());
    assert!(tab.finish_send(SendId(7), None));
    assert!(!tab.is_sending());
    assert!(tab.history().is_empty());

    let mut blank = RecastTab::blank();
    assert!(matches!(
        blank.begin_send(SendId(1)),
        Err(RecastError::NoTarget(_))
    ));
    blank.set_target(Some(target()));
    assert!(matches!(
        blank.begin_send(SendId(1)),
        Err(RecastError::EmptyRequest(_))
    ));
}

#[test]
fn resend_of_history_entry_sends_that_entry() {
    let mut tab = RecastTab::from_message(req("/a"), target());
    sent(&mut tab, 1, 200);
    tab.set_request(req("/b"));
    sent(&mut tab, 2, 200);
    tab.history_prev();
    let spec = tab.begin_send(SendId(3)).unwrap();
    assert_eq!(spec.request, req("/a"));
    tab.finish_send(SendId(3), Some(item("/a", 200)));
    assert_eq!(tab.view(), HistoryView::Entry(2));
}

// ---- set -------------------------------------------------------------------

fn set_of(n: usize) -> (RecastSet, Vec<TabId>) {
    let mut set = RecastSet::new();
    let ids = (0..n)
        .map(|i| set.open_message(req(&format!("/{i}")), target()))
        .collect();
    (set, ids)
}

#[test]
fn set_lifecycle() {
    let (mut set, ids) = set_of(3);
    assert_eq!(set.len(), 3);
    assert_eq!(ids, vec![TabId(1), TabId(2), TabId(3)]);
    assert_eq!(set.active_id(), Some(TabId(3)), "newest tab is active");
    assert!(set.rename(ids[0], Some("first".into())));
    assert_eq!(set.tab(ids[0]).unwrap().title(), "first");
    assert!(!set.rename(TabId(99), None));

    let dup = set.duplicate(ids[0]).unwrap();
    assert_eq!(set.position(dup), Some(1));
    assert_eq!(set.active_id(), Some(dup));
    assert_eq!(set.tab(dup).unwrap().title(), "first");
    assert_eq!(set.tab(dup).unwrap().request(), &req("/0"));

    assert!(set.move_to(ids[2], 0));
    let order: Vec<_> = set.tabs().iter().map(RecastTab::id).collect();
    assert_eq!(order, vec![ids[2], ids[0], dup, ids[1]]);
    assert_eq!(set.active_id(), Some(dup), "active kept across moves");
    assert!(set.move_by(ids[2], 10));
    assert_eq!(set.position(ids[2]), Some(3));
    assert!(set.move_by(ids[2], -10));
    assert_eq!(set.position(ids[2]), Some(0));

    // Closing the active tab activates its right neighbour.
    set.close(dup).unwrap();
    assert_eq!(set.active_id(), Some(ids[1]));
    // Closing a tab left of the active one keeps the active tab.
    set.close(ids[2]).unwrap();
    assert_eq!(set.active_id(), Some(ids[1]));
    // Closing the last (active) tab activates the new last.
    set.close(ids[1]).unwrap();
    assert_eq!(set.active_id(), Some(ids[0]));
    set.close(ids[0]).unwrap();
    assert!(set.is_empty());
    assert_eq!(set.active_id(), None);
    assert!(set.close(ids[0]).is_none());
    // Ids are never reused.
    assert_eq!(set.open_blank(), TabId(5));
}

#[test]
fn set_navigation_reports_edges() {
    let mut empty = RecastSet::new();
    assert_eq!(empty.next_tab(), TabNav::Empty);
    assert_eq!(empty.prev_tab(), TabNav::Empty);

    let (mut set, ids) = set_of(3);
    assert_eq!(set.next_tab(), TabNav::PastEnd { wrap_to: ids[0] });
    assert_eq!(set.active_id(), Some(ids[2]), "past-end does not move");
    assert_eq!(set.prev_tab(), TabNav::Moved(ids[1]));
    assert_eq!(set.prev_tab(), TabNav::Moved(ids[0]));
    assert_eq!(set.prev_tab(), TabNav::PastStart { wrap_to: ids[2] });
    assert_eq!(set.active_id(), Some(ids[0]));
    assert!(set.activate(ids[2]));
    assert!(!set.activate(TabId(42)));
    assert_eq!(set.next_tab(), TabNav::PastEnd { wrap_to: ids[0] });
}

#[test]
fn closing_cancels_in_flight_send() {
    let (mut set, ids) = set_of(1);
    let spec = set.tab_mut(ids[0]).unwrap().begin_send(SendId(1)).unwrap();
    let tab = set.close(ids[0]).unwrap();
    assert!(spec.cancel.is_cancelled());
    drop(tab);
}

#[test]
fn apply_events() {
    let (mut set, ids) = set_of(2);
    set.tab_mut(ids[0]).unwrap().begin_send(SendId(1)).unwrap();
    let completed = RecastEvent::Completed {
        tab: ids[0],
        send: SendId(1),
        summary: SendSummary {
            status: Some(200),
            response_len: 0,
            elapsed: Duration::ZERO,
            redirects: 0,
        },
        item: Box::new(item("/0", 200)),
        history_ids: vec![],
    };
    assert!(set.apply(&completed));
    assert!(!set.apply(&completed), "applying twice is a no-op");
    assert_eq!(set.tab(ids[0]).unwrap().history().len(), 1);
    assert!(!set.apply(&RecastEvent::Cancelled {
        tab: TabId(77),
        send: SendId(1)
    }));
}

// ---- options ---------------------------------------------------------------

#[test]
fn prepare_request_options() {
    let raw = HttpMessage::request("POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\n\r\nabcd");
    let off = TabOptions {
        update_content_length: false,
        ..TabOptions::default()
    };
    assert_eq!(
        prepare_request(&raw, &off).unwrap(),
        raw,
        "bytes untouched with the switch off"
    );
    // B7: the default fixes the length.
    let opts = TabOptions::default();
    assert_eq!(
        prepare_request(&raw, &opts).unwrap().as_bytes(),
        b"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 4\r\n\r\nabcd"
    );
    // ... and leaves alone what the opt-in path left alone: no body and no
    // length, and a `Transfer-Encoding`.
    for same in [
        "GET / HTTP/1.1\r\nHost: a\r\n\r\n",
        "POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nabcd\r\n0\r\n\r\n",
        "POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\nContent-Length: 1\r\n\r\n0\r\n\r\n",
    ] {
        let raw = HttpMessage::request(same);
        assert_eq!(prepare_request(&raw, &opts).unwrap(), raw, "{same:?}");
    }
    let opts = TabOptions {
        protocol: ProtocolPreference::Http2,
        ..off.clone()
    };
    assert!(prepare_request(&raw, &opts)
        .unwrap()
        .as_bytes()
        .starts_with(b"POST / HTTP/2\r\n"));
    let h2 = HttpMessage::h2_request(b"GET", b"a", b"/", &[], b"");
    let opts = TabOptions {
        protocol: ProtocolPreference::Http1,
        ..TabOptions::default()
    };
    assert!(prepare_request(&h2, &opts)
        .unwrap()
        .as_bytes()
        .starts_with(b"GET / HTTP/1.1\r\n"));
}

/// QA-197: the "fix Content-Length on cast" switch leaves a framed request
/// (HTTP/2, which frames the body itself) alone — the editor never warns
/// about a missing length there, so the cast must not silently add one. An
/// HTTP/1.1 request, and one explicitly downgraded from HTTP/2, still get
/// the fix.
#[test]
fn the_length_switch_leaves_a_framed_request_alone() {
    let fix = TabOptions {
        update_content_length: true,
        ..TabOptions::default()
    };
    // An `HTTP/2` text request with a body but no Content-Length: untouched.
    let h2 = HttpMessage::request("POST /h2 HTTP/2\r\nHost: a\r\n\r\nhello=world");
    let out = prepare_request(&h2, &fix).unwrap();
    assert!(
        out.header_value("content-length").is_none(),
        "no length added to a framed request"
    );
    assert!(
        out.as_bytes().starts_with(b"POST /h2 HTTP/2\r\n"),
        "version kept"
    );
    // Downgrading to HTTP/1.1 and fixing the length: now it is framed by
    // Content-Length, so one is written.
    let both = TabOptions {
        update_content_length: true,
        protocol: ProtocolPreference::Http1,
        ..TabOptions::default()
    };
    let out = prepare_request(&h2, &both).unwrap();
    assert!(out.as_bytes().starts_with(b"POST /h2 HTTP/1.1\r\n"));
    assert_eq!(
        out.header_value("content-length"),
        Some(&b"11"[..]),
        "{}",
        String::from_utf8_lossy(out.as_bytes())
    );
}

// ---- persistence -----------------------------------------------------------

#[test]
fn serde_round_trip() {
    let (mut set, ids) = set_of(2);
    {
        let tab = set.tab_mut(ids[0]).unwrap();
        tab.rename(Some("named".into()));
        let mut t = target();
        t.sni_override = Some("sni.example".into());
        tab.set_target(Some(t));
        tab.options_mut().follow_redirects = RedirectPolicy::SameOrigin;
        tab.options_mut().max_redirects = 3;
        tab.options_mut().update_content_length = true;
        tab.options_mut().protocol = ProtocolPreference::Http2;
        tab.options_mut().timeout = Some(Duration::from_millis(1500));
        let mut it = item("/0", 302);
        it.protocol = Some(Protocol::Http2);
        it.redirects.push(Hop {
            target: Target::new(Scheme::Http, "b", 8080),
            request: HttpMessage::request(b"GET /\xff HTTP/1.1\r\n\r\n".to_vec()),
            response: HttpMessage::response("HTTP/1.1 200 OK\r\n\r\n\x00\x01"),
            timings: SendTimings {
                connect: Some(Duration::from_millis(3)),
                tls: None,
                ttfb: Some(Duration::from_millis(5)),
                total: Duration::from_millis(9),
            },
            protocol: Some(Protocol::Http1),
            response_truncated: true,
            response_not_kept: None,
            unhooked: None,
            written: None,
        });
        it.error = Some("boom".into());
        it.elapsed = Duration::from_millis(12);
        tab.begin_send(SendId(1)).unwrap();
        tab.finish_send(SendId(1), Some(it));
        tab.set_request(HttpMessage::request(
            b"PUT /bin HTTP/1.1\r\n\r\n\x00\xff".to_vec(),
        ));
    }
    set.tab_mut(ids[1]).unwrap().begin_send(SendId(2)).unwrap();
    set.activate(ids[0]);

    let json = serde_json::to_string(&set).unwrap();
    let back: RecastSet = serde_json::from_str(&json).unwrap();
    assert_eq!(back.len(), 2);
    assert_eq!(back.active_id(), Some(ids[0]));
    let (a, b) = (back.tab(ids[0]).unwrap(), set.tab(ids[0]).unwrap());
    assert_eq!(a.title(), "named");
    assert_eq!(a.target(), b.target());
    assert_eq!(a.options(), b.options());
    assert_eq!(a.history(), b.history());
    assert_eq!(a.request(), b.request());
    assert_eq!(a.response(), b.response());
    assert_eq!(a.view(), b.view());
    assert_eq!(a.has_draft(), b.has_draft());
    assert!(
        !back.tab(ids[1]).unwrap().is_sending(),
        "in-flight not persisted"
    );
    // Ids continue after the persisted ones.
    let mut back = back;
    assert_eq!(back.open_blank(), TabId(3));
}

#[test]
fn deserialising_bad_data_is_sanitised_or_rejected() {
    // Duplicate/zero ids, dangling view and active, no next_id.
    let msg = base64_of("GET / HTTP/1.1\r\n\r\n");
    let json = format!(
        r#"{{"tabs":[
            {{"id":5,"request":"{msg}","view":{{"entry":9}}}},
            {{"id":5,"request":"{msg}"}},
            {{"id":0,"request":"{msg}"}}
        ],"active":42}}"#
    );
    let set: RecastSet = serde_json::from_str(&json).unwrap();
    let ids: Vec<_> = set.tabs().iter().map(RecastTab::id).collect();
    assert_eq!(ids, vec![TabId(5), TabId(6), TabId(7)]);
    assert_eq!(set.active_id(), Some(TabId(5)));
    assert_eq!(set.tabs()[0].view(), HistoryView::Draft);

    let bad_b64 = r#"{"tabs":[{"id":1,"request":"!!!"}]}"#;
    assert!(serde_json::from_str::<RecastSet>(bad_b64).is_err());
    let bad_scheme = format!(
        r#"{{"tabs":[{{"id":1,"request":"{msg}","target":{{"scheme":"ftp","host":"h","port":1}}}}]}}"#
    );
    assert!(serde_json::from_str::<RecastSet>(&bad_scheme).is_err());
}

fn base64_of(s: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(s)
}

#[test]
fn the_content_length_switch_is_saved_and_old_projects_load_it_off() {
    // QA C5: the per-tab "Fix Content-Length on send" switch survives a
    // save and a load; projects written before it (no `options`, or
    // options without the field) load with it off.
    let msg = base64_of("POST / HTTP/1.1\r\nContent-Length: 1\r\n\r\nabc");
    let old = format!(
        r#"{{"tabs":[
            {{"id":1,"request":"{msg}"}},
            {{"id":2,"request":"{msg}","options":{{"max_redirects":3}}}}
        ],"active":1}}"#
    );
    let mut set: RecastSet = serde_json::from_str(&old).unwrap();
    assert!(set
        .tabs()
        .iter()
        .all(|t| !t.options().update_content_length));
    assert_eq!(set.tabs()[1].options().max_redirects, 3);
    set.tab_mut(TabId(2))
        .unwrap()
        .options_mut()
        .update_content_length = true;
    // B7: a new tab has it on, and one switched off stays off in the file.
    let fresh = set.open(RecastTab::from_message(req("/new"), target()));
    let off = set.open(RecastTab::from_message(req("/off"), target()));
    assert!(set.tab(fresh).unwrap().options().update_content_length);
    set.tab_mut(off)
        .unwrap()
        .options_mut()
        .update_content_length = false;
    let json = serde_json::to_string(&set).unwrap();
    let back: RecastSet = serde_json::from_str(&json).unwrap();
    let on: Vec<bool> = back
        .tabs()
        .iter()
        .map(|t| t.options().update_content_length)
        .collect();
    assert_eq!(on, [false, true, true, false]);
    // The draft is stored as written, stale length and all.
    assert_eq!(
        back.tabs()[1].request().as_bytes(),
        b"POST / HTTP/1.1\r\nContent-Length: 1\r\n\r\nabc"
    );
}

/// QA-1920: an attempt a group cast rendered keeps its template; a cast
/// of the shown attempt reads that (with `{{tok}}`), not the bytes with an
/// earlier cast's value. The template survives the project file; an
/// attempt with none (a single cast, an older file) reads as sent.
#[test]
fn a_rendered_attempt_casts_its_template() {
    let mut tab = RecastTab::from_message(req("/item/{{tok}}"), target());
    tab.begin_send(SendId(1)).unwrap();
    let mut it = item("/item/TOK1", 200);
    it.template = Some(req("/item/{{tok}}"));
    assert!(tab.finish_send(SendId(1), Some(it)));
    assert_eq!(tab.view(), HistoryView::Entry(0));
    assert_eq!(
        tab.request(),
        &req("/item/TOK1"),
        "the attempt shows what went"
    );
    assert_eq!(tab.cast_template(), &req("/item/{{tok}}"));
    let json = serde_json::to_string(&tab).unwrap();
    let back: RecastTab = serde_json::from_str(&json).unwrap();
    assert_eq!(back.cast_template(), &req("/item/{{tok}}"));
    // No template: the attempt as sent; the draft: itself.
    let mut plain = RecastTab::from_message(req("/a"), target());
    sent(&mut plain, 1, 200);
    assert_eq!(plain.cast_template(), &req("/a"));
    assert!(!serde_json::to_string(&plain).unwrap().contains("template"));
    plain.set_request(req("/b"));
    assert_eq!(plain.cast_template(), &req("/b"));
}

/// QA-1920: the one read check, in every mode. A sequence member reads
/// only what an earlier member captures; `at once` serves no read at all;
/// `one request` sends the shown member alone; a member with no template
/// is skipped.
#[test]
fn capture_problem_follows_the_mode() {
    let (a, b, c) = (TabId(1), TabId(2), TabId(3));
    let mut producer = GroupMember::new(b);
    producer.captures = vec![CaptureDef::new("tok", CaptureWhere::Regex, "t=(\\w+)")];
    let members = vec![GroupMember::new(a), producer, GroupMember::new(c)];
    let requests = [
        "GET / HTTP/1.1\r\n\r\n",
        "GET /t HTTP/1.1\r\n\r\n",
        "GET /item/{{ tok }} HTTP/1.1\r\n\r\n",
    ]
    .map(|r| HttpMessage::request(r).typed());
    let reads = |tab: TabId| requests.get(usize::try_from(tab.0).ok()?.checked_sub(1)?);
    // Text that came with a request reads nothing.
    let recorded = HttpMessage::request(requests[2].raw().clone());
    let members_of = [GroupMember::new(a), members[1].clone(), GroupMember::new(c)];
    let text = |tab: TabId| (tab == c).then_some(&recorded);
    assert!(capture_problem(GroupMode::AtOnce, &members_of, a, text).is_none());
    for mode in [
        GroupMode::SequenceOneConnection,
        GroupMode::SequenceSeparateConnections,
    ] {
        assert_eq!(capture_problem(mode, &members, a, reads), None, "{mode:?}");
    }
    assert_eq!(
        capture_problem(GroupMode::AtOnce, &members, a, reads),
        Some(CaptureProblem {
            tab: c,
            name: "tok".into(),
            at_once: true
        })
    );
    // `one request`: the shown member alone.
    assert!(capture_problem(GroupMode::OneRequest, &members, a, reads).is_none());
    let one = capture_problem(GroupMode::OneRequest, &members, c, reads);
    assert_eq!(one.map(|p| (p.tab, p.at_once)), Some((c, false)));
    // The reader before the producer: no earlier member captures it.
    let swapped = vec![members[2].clone(), members[1].clone()];
    let late = capture_problem(GroupMode::SequenceOneConnection, &swapped, c, reads);
    assert_eq!(
        late.map(|p| p.error("GET /item".into()).to_string()),
        Some("GET /item uses {{tok}}: no earlier item captures it".to_owned())
    );
    assert!(capture_problem(GroupMode::AtOnce, &members, a, |_| None).is_none());
}

// ---- AP6 §17: who set the title ------------------------------------------

#[test]
fn the_apprentice_names_only_tabs_the_operator_did_not() {
    let mut tab = RecastTab::from_message(req("/cart"), target());
    assert_eq!(tab.title_by(), TitleBy::Auto);
    let before = tab.request().as_bytes().to_vec();
    tab.rename_by_apprentice("cart view", 7).unwrap();
    assert_eq!(tab.title(), "cart view");
    assert_eq!(tab.title_by(), TitleBy::Apprentice);
    assert_eq!(tab.named_for(), Some(7));
    assert_eq!(
        &before,
        tab.request().as_bytes(),
        "the request is untouched"
    );
    assert_eq!(tab.target(), Some(&target()));
    // A new name for a changed request is fine.
    tab.rename_by_apprentice("cart update", 8).unwrap();
    // The operator renames: from now on it is theirs, for good.
    tab.rename(Some("mine".into()));
    assert_eq!(
        tab.rename_by_apprentice("ignore", 9),
        Err(NameRefused::OperatorNamed)
    );
    assert_eq!(tab.title(), "mine");
    // Clearing it back to the automatic title is the operator's choice too.
    tab.rename(None);
    assert_eq!(tab.title(), "GET /cart");
    assert!(tab.rename_by_apprentice("again", 10).is_err());
}

#[test]
fn restore_puts_back_the_automatic_title_and_locks_it() {
    let mut tab = RecastTab::from_message(req("/a"), target());
    assert!(!tab.restore_title(), "nothing to restore");
    tab.rename_by_apprentice("x", 1).unwrap();
    assert!(tab.restore_title());
    assert_eq!(tab.title(), "GET /a");
    assert_eq!(tab.title_by(), TitleBy::Operator);
    assert!(tab.rename_by_apprentice("y", 2).is_err());
    assert!(!tab.restore_title());
}

#[test]
fn the_title_origin_round_trips_and_old_files_read_safely() {
    let mut set = RecastSet::new();
    let a = set.open(RecastTab::from_message(req("/a"), target()));
    let b = set.open(RecastTab::from_message(req("/b"), target()));
    let c = set.open(RecastTab::from_message(req("/c"), target()));
    set.rename_by_apprentice(a, "by apprentice", 42).unwrap();
    set.rename(b, Some("by me".into()));
    let json = serde_json::to_string(&set).unwrap();
    let back: RecastSet = serde_json::from_str(&json).unwrap();
    let ta = back.tab(a).unwrap();
    assert_eq!(ta.title_by(), TitleBy::Apprentice);
    assert_eq!(ta.named_for(), Some(42));
    assert_eq!(back.tab(b).unwrap().title_by(), TitleBy::Operator);
    assert_eq!(back.tab(c).unwrap().title_by(), TitleBy::Auto);
    // An older file has a title and no origin: read as the operator's.
    let old = json
        .replace("\"title_by\":\"apprentice\",", "")
        .replace("\"title_by\":\"operator\",", "")
        .replace("\"named_for\":42,", "");
    assert!(!old.contains("title_by"), "{old}");
    let mut back: RecastSet = serde_json::from_str(&old).unwrap();
    assert_eq!(back.tab(a).unwrap().title_by(), TitleBy::Operator);
    assert!(back.rename_by_apprentice(a, "z", 1).is_err());
    assert_eq!(back.tab(c).unwrap().title_by(), TitleBy::Auto);
    assert_eq!(
        RecastSet::new().rename_by_apprentice(TabId(99), "z", 1),
        Err(NameRefused::NoTab)
    );
}

/// QA-2160: a file that says "automatic" but carries a title (hand-edited
/// or foreign) loads as the operator's title: the namer never replaces it.
#[test]
fn an_auto_origin_with_a_title_loads_as_the_operators() {
    let mut set = RecastSet::new();
    let a = set.open(RecastTab::from_message(req("/a"), target()));
    set.rename(a, Some("mine".into()));
    let json = serde_json::to_string(&set).unwrap();
    let forged = json.replace("\"title_by\":\"operator\"", "\"title_by\":\"auto\"");
    assert!(forged.contains("\"auto\""), "{forged}");
    let mut back: RecastSet = serde_json::from_str(&forged).unwrap();
    assert_eq!(back.tab(a).unwrap().title_by(), TitleBy::Operator);
    assert!(back.rename_by_apprentice(a, "z", 1).is_err());
}
