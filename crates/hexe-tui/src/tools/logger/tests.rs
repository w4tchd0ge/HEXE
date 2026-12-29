//! Logger tests (G3): the tool against a fake history API that answers
//! from an in-memory row list (bases, source, status, method, host and
//! text filters, id order), rendering snapshots, and the real engine.

use crate::tools::Sources as _;
use std::cell::RefCell;
use std::time::{Duration, Instant, UNIX_EPOCH};

use hexe_core::history::{
    EntryTimings, Highlight, HistoryCursor, HistoryId, HistoryOutcome, HistoryQuery, HistoryRecord,
    HistorySummary, HistoryTally, MimeKind, SortColumn, SortDir, ToolSource,
};
use hexe_core::http::HttpMessage;
use hexe_core::net::Scheme;

use super::actions::{LoggerCmd, SourceChip};
use super::*;
use crate::app::AppState;
use crate::engine::notice::Snapshot;
use crate::keymap::Keymap;
use crate::testkit::App;
use crate::tools::proxy::actions::StatusClass;
use crate::tools::{ComparePart, Handled};

// ---- fake engine ----------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Call {
    Query(RequestId, HistoryQuery),
    Count(RequestId, HistoryQuery, Option<HistoryCursor>),
    Load(RequestId, HistoryId),
    Delete(Vec<HistoryId>),
    Other,
}

#[derive(Debug, Default)]
struct Fake {
    next: RefCell<RequestId>,
    calls: RefCell<Vec<Call>>,
}

impl Fake {
    fn id(&self) -> RequestId {
        let mut n = self.next.borrow_mut();
        *n += 1;
        *n
    }

    fn take(&self) -> Vec<Call> {
        std::mem::take(&mut *self.calls.borrow_mut())
    }

    fn push(&self, c: Call) {
        self.calls.borrow_mut().push(c);
    }
}

impl HistoryApi for Fake {
    fn query(&self, query: HistoryQuery, _at: Option<HistoryCursor>) -> RequestId {
        let id = self.id();
        self.push(Call::Query(id, query));
        id
    }
    fn count(&self, query: HistoryQuery, at: Option<HistoryCursor>) -> RequestId {
        let id = self.id();
        self.push(Call::Count(id, query, at));
        id
    }
    fn load(&self, hid: HistoryId) -> RequestId {
        let id = self.id();
        self.push(Call::Load(id, hid));
        id
    }
    fn set_highlight(&self, _id: HistoryId, _h: Option<Highlight>) {
        self.push(Call::Other);
    }
    fn set_comment(&self, _id: HistoryId, _c: Option<String>) {
        self.push(Call::Other);
    }
    fn delete(&self, ids: Vec<HistoryId>) {
        self.push(Call::Delete(ids));
    }
}

const SOURCES: [ToolSource; 3] = [ToolSource::Proxy, ToolSource::Recast, ToolSource::Ritual];

/// Row `id`: the source cycles proxy, recast, ritual.
pub(crate) fn row(id: i64) -> HistorySummary {
    let paths = ["/", "/login", "/api/users/42", "/search?q=x"];
    let path = paths[(id as usize) % paths.len()];
    let status = [200u16, 302, 404, 500][(id as usize) % 4];
    let started = UNIX_EPOCH + Duration::from_secs(1_700_000_000 + id as u64);
    HistorySummary {
        id: HistoryId(id),
        source: SOURCES[(id as usize) % 3].clone(),
        exchange_id: None,
        started,
        completed: Some(started + Duration::from_millis(40)),
        timings: EntryTimings {
            total: Some(Duration::from_millis(30 + id as u64)),
            ..EntryTimings::default()
        },
        client_addr: None,
        scheme: Scheme::Https,
        host: if id % 2 == 0 {
            "shop.test".into()
        } else {
            "api.shop.test".into()
        },
        port: 443,
        method: if id % 5 == 0 { "POST" } else { "GET" }.into(),
        url: path.into(),
        http_version: Some("HTTP/1.1".into()),
        status: Some(status),
        request_len: 100,
        response_len: Some(500 + id as u64),
        mime: Some(MimeKind::Html),
        media_type: None,
        title: None,
        has_params: path.contains('?'),
        tls: true,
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
    }
}

fn rows(n: i64) -> Vec<HistorySummary> {
    (1..=n).map(row).collect()
}

/// Rows in `q`'s base.
fn in_base<'a>(all: &'a [HistorySummary], q: &HistoryQuery) -> Vec<&'a HistorySummary> {
    all.iter().filter(|r| q.base.matches(r)).collect()
}

/// Rows matching `q` (id order, either direction).
fn matching<'a>(all: &'a [HistorySummary], q: &HistoryQuery) -> Vec<&'a HistorySummary> {
    assert_eq!(q.sort.0, SortColumn::Id, "the fake sorts by id only");
    let mut v: Vec<&HistorySummary> = in_base(all, q)
        .into_iter()
        .filter(|r| q.text.as_deref().is_none_or(|t| r.url.contains(t)))
        .filter(|r| q.sources.is_empty() || q.sources.contains(&r.source))
        .filter(|r| q.method.as_deref().is_none_or(|m| r.method == m))
        .filter(|r| {
            q.host
                .as_deref()
                .is_none_or(|h| r.host.eq_ignore_ascii_case(h))
        })
        .filter(|r| {
            q.status.is_empty()
                || r.status
                    .is_some_and(|s| q.status.iter().any(|x| x.contains(&s)))
        })
        .collect();
    if q.sort.1 == SortDir::Desc {
        v.reverse();
    }
    v
}

fn tally(all: &[HistorySummary], q: &HistoryQuery, at: Option<&HistoryCursor>) -> HistoryTally {
    let m = matching(all, q);
    HistoryTally {
        matched: m.len() as u64,
        total: in_base(all, q).len() as u64,
        last_id: all.iter().map(|r| r.id).max(),
        position: at.and_then(|c| m.iter().position(|r| r.id == c.id).map(|p| p as u64)),
    }
}

fn page_of(all: &[HistorySummary], q: &HistoryQuery) -> Vec<HistorySummary> {
    let asc = q.sort.1 == SortDir::Asc;
    matching(all, q)
        .into_iter()
        .filter(|r| {
            q.after
                .as_ref()
                .is_none_or(|c| if asc { r.id > c.id } else { r.id < c.id })
        })
        .skip(q.offset as usize)
        .take(q.limit as usize)
        .cloned()
        .collect()
}

fn record(s: &HistorySummary) -> HistoryRecord {
    let req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: hexe-test\r\n\r\n",
        s.method, s.url, s.host
    );
    let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\n\r\nhi";
    HistoryRecord {
        summary: s.clone(),
        request: HttpMessage::request(req.into_bytes()),
        response: Some(HttpMessage::response(resp.as_bytes().to_vec())),
        request_original: None,
    }
}

/// Answers every outstanding call (repeatedly, as answers cause more).
fn serve(l: &mut Logger, fake: &Fake, all: &[HistorySummary]) -> Vec<Call> {
    let mut seen = Vec::new();
    for _ in 0..20 {
        let calls = fake.take();
        if calls.is_empty() {
            break;
        }
        for c in &calls {
            let notice = match c {
                Call::Count(id, q, at) => EngineNotice::HistoryCount {
                    request: *id,
                    result: Ok(tally(all, q, at.as_ref())),
                },
                Call::Query(id, q) => EngineNotice::HistoryPage {
                    request: *id,
                    result: Ok(page_of(all, q)),
                    tally: Some(tally(all, q, None)),
                },
                Call::Load(id, hid) => EngineNotice::HistoryRecord {
                    request: *id,
                    result: Ok(all
                        .iter()
                        .find(|r| r.id == *hid)
                        .map(|s| Box::new(record(s)))),
                },
                _ => continue,
            };
            l.on_notice(&notice, Some(fake), Instant::now());
        }
        seen.extend(calls);
    }
    seen
}

/// A Logger showing `all`.
fn loaded(all: &[HistorySummary], fake: &Fake) -> Logger {
    let mut l = Logger::default();
    l.table.requery(Some(fake));
    serve(&mut l, fake, all);
    l
}

fn act(l: &mut Logger, fake: &Fake, action: Action) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    l.handle_with(&action, Some(fake), &mut cx);
    cx.take_requests()
}

/// The last query or count the Logger asked for.
fn last_query(calls: &[Call]) -> HistoryQuery {
    calls
        .iter()
        .rev()
        .find_map(|c| match c {
            Call::Query(_, q) | Call::Count(_, q, _) => Some(q.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no query in {calls:?}"))
}

fn added(l: &mut Logger, fake: &Fake, all: &mut Vec<HistorySummary>, now: Instant) {
    let next = all.last().map_or(1, |r| r.id.0 + 1);
    let r = row(next);
    all.push(r.clone());
    l.on_notice(
        &EngineNotice::HistoryAdded {
            summary: Box::new(r),
            total: all.len() as u64,
        },
        Some(fake),
        now,
    );
}

fn toasts(reqs: &[AppRequest]) -> Vec<String> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

// ---- model ----------------------------------------------------------------

#[test]
fn the_log_is_every_tool_and_filters_by_source_status_method_and_host() {
    let all = rows(30);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    assert_eq!((l.table.matched(), l.table.total()), (Some(30), Some(30)));
    assert!(l.table.base().is_empty(), "every tool, nothing hidden");

    // A source chip.
    act(
        &mut l,
        &fake,
        Action::Logger(LoggerCmd::Source(SourceChip::Recast)),
    );
    let calls = serve(&mut l, &fake, &all);
    assert_eq!(last_query(&calls).sources, vec![ToolSource::Recast]);
    assert_eq!(l.table.matched(), Some(10));
    assert!(l.table.filter.is_active());
    // A status chip on top.
    act(
        &mut l,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::Status(
            StatusClass::ClientError,
        ))),
    );
    serve(&mut l, &fake, &all);
    let want = all
        .iter()
        .filter(|r| r.source == ToolSource::Recast && r.status == Some(404))
        .count() as u64;
    assert_eq!(l.table.matched(), Some(want));

    // Structured terms in the filter bar.
    act(
        &mut l,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::Clear)),
    );
    act(&mut l, &fake, Action::Search);
    act(
        &mut l,
        &fake,
        Action::Paste("method:post host:SHOP.test".into()),
    );
    act(&mut l, &fake, Action::Confirm);
    let calls = serve(&mut l, &fake, &all);
    let q = last_query(&calls);
    assert_eq!(q.method.as_deref(), Some("POST"));
    assert_eq!(q.host.as_deref(), Some("SHOP.test"));
    assert_eq!(q.text, None);
    let want = all
        .iter()
        .filter(|r| r.method == "POST" && r.host == "shop.test")
        .count() as u64;
    assert_eq!(l.table.matched(), Some(want));
}

#[test]
fn proxy_history_is_over_proxy_rows_only() {
    let fake = Fake::default();
    let mut p = crate::tools::proxy::Proxy::default();
    let mut cx = ToolCx::default();
    p.handle_apis(&Action::ScrollTop, Some(&fake), None, &mut cx);
    p.on_notice(
        &EngineNotice::Resync(Snapshot::default()),
        Some(&fake),
        Instant::now(),
    );
    let q = last_query(&fake.take());
    assert_eq!(q.base.sources, vec![ToolSource::Proxy]);
}

#[test]
fn pause_leaves_new_requests_out_and_resume_keeps_them_out() {
    let mut all = rows(9);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    let t0 = Instant::now();

    let reqs = act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
    assert!(l.is_paused());
    assert_eq!(
        toasts(&reqs),
        ["Logging paused · new requests are left out"]
    );
    let calls = serve(&mut l, &fake, &all);
    assert_eq!(
        last_query(&calls).base.hidden_ids,
        vec![HistoryId(10)..=HistoryId(i64::MAX)]
    );
    assert_eq!(l.table.matched(), Some(9));

    // Three requests from any tool while paused: left out, counted.
    for _ in 0..3 {
        added(&mut l, &fake, &mut all, t0);
    }
    assert!(fake.take().is_empty(), "no queries for rows left out");
    assert_eq!(l.table.matched(), Some(9));
    assert_eq!(l.missed(), 3);
    l.table.on_tick(t0 + Duration::from_secs(1), Some(&fake));
    serve(&mut l, &fake, &all);
    assert_eq!((l.table.matched(), l.table.total()), (Some(9), Some(9)));

    let reqs = act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
    assert_eq!(
        toasts(&reqs),
        ["Logging resumed · 3 left out · Show cleared and paused requests"]
    );
    let calls = serve(&mut l, &fake, &all);
    assert_eq!(
        last_query(&calls).base.hidden_ids,
        vec![HistoryId(10)..=HistoryId(12)]
    );
    // New requests are logged again, the paused ones stay out.
    added(&mut l, &fake, &mut all, t0);
    l.table.on_tick(t0 + Duration::from_secs(1), Some(&fake));
    serve(&mut l, &fake, &all);
    assert_eq!(l.table.matched(), Some(10));
    assert_eq!(l.table.total(), Some(10));

    // Show all brings them back.
    act(&mut l, &fake, Action::Logger(LoggerCmd::ShowAll));
    serve(&mut l, &fake, &all);
    assert_eq!(l.table.matched(), Some(13));
}

/// QA [G3]: the pause span's ends are the store's watermarks when the
/// probes ran, not the last notice seen: a row recorded before the pause
/// whose notice is late is logged, rows recorded while paused whose
/// notices were dropped or arrive after the resume stay out, and "N not
/// logged" counts the dropped ones once a count reads past them.
#[test]
fn pause_ends_are_store_watermarks_not_notice_timing() {
    let mut all = rows(9);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    let t0 = Instant::now();

    // Row 10 is recorded just before the click; its notice is late.
    all.push(row(10));
    act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
    assert!(l.is_paused());
    serve(&mut l, &fake, &all);
    assert_eq!(
        l.table.base().hidden_ids,
        vec![HistoryId(11)..=HistoryId(i64::MAX)],
        "the span starts after the store's watermark at the pause"
    );
    assert_eq!(l.table.matched(), Some(10), "row 10 is logged");
    assert_eq!(l.missed(), 0);

    // Three rows while paused; their notices are dropped (a Resync
    // follows), so only a count sees them.
    for id in 11..=13 {
        all.push(row(id));
    }
    l.on_notice(&EngineNotice::Resync(Snapshot::default()), Some(&fake), t0);
    serve(&mut l, &fake, &all);
    assert_eq!(l.missed(), 3, "dropped notices are counted");
    assert_eq!(l.table.matched(), Some(10));

    // Two more just before the resume; their notices come after it.
    all.push(row(14));
    all.push(row(15));
    let reqs = act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
    assert_eq!(
        toasts(&reqs),
        ["Logging resumed · 3 left out · Show cleared and paused requests"]
    );
    assert!(!l.is_paused(), "resumed at once");
    assert_eq!(
        l.table.base().hidden_ids,
        vec![HistoryId(11)..=HistoryId(i64::MAX)],
        "rows stay out until the watermark is in"
    );
    serve(&mut l, &fake, &all);
    assert_eq!(
        l.table.base().hidden_ids,
        vec![HistoryId(11)..=HistoryId(15)]
    );
    for id in [14, 15] {
        l.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(row(id)),
                total: all.len() as u64,
            },
            Some(&fake),
            t0,
        );
    }
    // A row after the resume is logged; the late notices change nothing.
    added(&mut l, &fake, &mut all, t0);
    l.table.on_tick(t0 + Duration::from_secs(1), Some(&fake));
    serve(&mut l, &fake, &all);
    assert_eq!((l.table.matched(), l.table.total()), (Some(11), Some(11)));
    // Newest first (playtest B3): the new row is the top one.
    assert!(l.table.row(0).is_some_and(|r| r.id == HistoryId(16)));
}

/// QA [G3]: pausing again while the resume's watermark is on its way
/// closes the first span at the last id seen and opens a new one; the
/// stale probe answer changes nothing.
#[test]
fn pause_again_before_the_resume_watermark_arrives() {
    let mut all = rows(3);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
    serve(&mut l, &fake, &all);
    added(&mut l, &fake, &mut all, Instant::now());
    act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
    let stale = fake.take();
    act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
    assert!(l.is_paused());
    assert_eq!(l.gaps, vec![HistoryId(4)..=HistoryId(4)]);
    // The resume's probe answers late: ignored.
    for c in &stale {
        if let Call::Count(id, q, at) = c {
            l.on_notice(
                &EngineNotice::HistoryCount {
                    request: *id,
                    result: Ok(tally(&all, q, at.as_ref())),
                },
                Some(&fake),
                Instant::now(),
            );
        }
    }
    serve(&mut l, &fake, &all);
    assert!(l.is_paused());
    assert_eq!(
        l.table.base().hidden_ids,
        vec![
            HistoryId(4)..=HistoryId(4),
            HistoryId(5)..=HistoryId(i64::MAX)
        ]
    );
}

/// QA [G3]: Proxy history never shows another tool's row, live-notified
/// or queried: no count change, no "N new", no row.
#[test]
fn proxy_history_ignores_other_tools_live_rows() {
    let all: Vec<HistorySummary> = rows(9)
        .into_iter()
        .filter(|r| r.source == ToolSource::Proxy)
        .collect();
    let fake = Fake::default();
    let mut t = HistoryTable::default().with_base(HistoryBase {
        sources: vec![ToolSource::Proxy],
        ..HistoryBase::default()
    });
    // Two rows in view of three: the first row selected is off the
    // newest end, so a new proxy row raises the badge.
    t.set_view_rows(2, Some(&fake));
    t.requery(Some(&fake));
    let answer = |t: &mut HistoryTable, fake: &Fake, all: &[HistorySummary]| {
        for _ in 0..10 {
            let calls = fake.take();
            if calls.is_empty() {
                break;
            }
            for c in calls {
                match c {
                    Call::Count(id, q, at) => {
                        t.on_count(id, &Ok(tally(all, &q, at.as_ref())), Some(fake));
                    }
                    Call::Query(id, q) => {
                        let tl = tally(all, &q, None);
                        t.on_page(id, &Ok(page_of(all, &q)), Some(&tl), Some(fake));
                    }
                    _ => {}
                }
            }
        }
    };
    answer(&mut t, &fake, &all);
    assert_eq!((t.matched(), t.total()), (Some(3), Some(3)));
    // Scroll off the newest end so new rows would raise the badge.
    t.select_first(Some(&fake));
    answer(&mut t, &fake, &all);

    let now = Instant::now();
    let mut store = all.clone();
    for id in [10, 11] {
        // Recast and Ritual rows (ids 10, 11 cycle to those).
        let r = row(id);
        assert_ne!(r.source, ToolSource::Proxy);
        store.push(r.clone());
        t.on_added(&r, 11, now, Some(&fake));
    }
    assert!(fake.take().is_empty(), "no query for another tool's row");
    assert_eq!((t.matched(), t.total(), t.unseen()), (Some(3), Some(3), 0));
    // A proxy row counts (and the badge counts it).
    let mut r = row(12);
    r.source = ToolSource::Proxy;
    store.push(r.clone());
    t.on_added(&r, 12, now, Some(&fake));
    t.on_tick(now + Duration::from_secs(1), Some(&fake));
    let proxy_only: Vec<HistorySummary> = store
        .iter()
        .filter(|r| r.source == ToolSource::Proxy)
        .cloned()
        .collect();
    answer(&mut t, &fake, &store);
    assert_eq!((t.matched(), t.total()), (Some(4), Some(4)));
    assert_eq!(t.unseen(), 1);
    for i in 0..4 {
        assert_eq!(t.row(i).map(|r| r.id), Some(proxy_only[i as usize].id));
    }
}

/// CQ-5 (QA-CQ4-11): the Logger's row for a pending exchange is replaced in
/// place at its end, and the exchange shown for it is read again.
#[test]
fn a_pending_rows_end_updates_the_logger_row_and_its_exchange() {
    let mut all = rows(3);
    all[2].status = None;
    all[2].response_len = None;
    all[2].outcome = HistoryOutcome::Pending;
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    // Playtest B3: newest first, so the pending row is the top one.
    act(&mut l, &fake, Action::ScrollTop);
    serve(&mut l, &fake, &all);
    assert_eq!(
        l.table.selected_row().map(|r| (r.id, r.outcome)),
        Some((HistoryId(3), HistoryOutcome::Pending))
    );
    assert!(l.loaded.is_some(), "its request is shown");
    let done = row(3);
    all[2] = done.clone();
    l.on_notice(
        &EngineNotice::HistoryUpdated {
            summary: Box::new(done),
        },
        Some(&fake),
        Instant::now(),
    );
    assert_eq!(
        l.table.selected_row().map(|r| (r.id, r.outcome)),
        Some((HistoryId(3), HistoryOutcome::Completed)),
        "replaced in place"
    );
    assert_eq!(l.table.total(), Some(3), "no second row");
    let calls = serve(&mut l, &fake, &all);
    assert!(
        calls
            .iter()
            .any(|c| matches!(c, Call::Load(_, id) if *id == HistoryId(3))),
        "the exchange is read again: {calls:?}"
    );
    assert_eq!(
        l.loaded.as_ref().map(|x| x.record.summary.outcome),
        Some(HistoryOutcome::Completed)
    );
}

/// QA-LOG-1: the answer came while the exchange was being read. It was read
/// without one, and stood there without one until the selection moved.
#[test]
fn an_answer_that_comes_during_the_read_is_shown() {
    let mut all = rows(3);
    all[2].status = None;
    all[2].response_len = None;
    all[2].outcome = HistoryOutcome::Pending;
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    act(&mut l, &fake, Action::ScrollBottom);
    serve(&mut l, &fake, &all);
    act(&mut l, &fake, Action::ScrollTop);
    let calls = fake.take();
    let read = calls.iter().find_map(|c| match c {
        Call::Load(request, HistoryId(3)) => Some(*request),
        _ => None,
    });
    let early = EngineNotice::HistoryRecord {
        request: read.unwrap_or_else(|| panic!("no read of the row: {calls:?}")),
        result: Ok(Some(Box::new(record(&all[2])))),
    };
    all[2] = row(3);
    let ended = EngineNotice::HistoryUpdated {
        summary: Box::new(row(3)),
    };
    for notice in [ended, early] {
        l.on_notice(&notice, Some(&fake), Instant::now());
    }
    serve(&mut l, &fake, &all);
    assert_eq!(
        l.loaded.as_ref().map(|x| x.record.summary.outcome),
        Some(HistoryOutcome::Completed)
    );
}

#[test]
fn pausing_is_bounded() {
    let mut all = rows(1);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    for _ in 0..MAX_GAPS {
        act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
        serve(&mut l, &fake, &all);
        added(&mut l, &fake, &mut all, Instant::now());
        act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
        // The resume's watermark closes the span.
        serve(&mut l, &fake, &all);
    }
    assert_eq!(l.gaps.len(), MAX_GAPS);
    let reqs = act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
    assert!(!l.is_paused());
    assert_eq!(toasts(&reqs), ["Too many pauses · clear or show all first"]);
    // A clear folds every gap into one.
    let reqs = act(&mut l, &fake, Action::Logger(LoggerCmd::Clear));
    let Some(AppRequest::Confirm(d)) = reqs.first() else {
        panic!("{reqs:?}");
    };
    let mut cx = ToolCx::default();
    l.on_dialog_with(d.id, true, Some(&fake), &mut cx);
    assert_eq!(l.gaps, vec![HistoryId(0)..=HistoryId(1 + MAX_GAPS as i64)]);
}

#[test]
fn clear_asks_first_then_starts_the_log_empty() {
    let mut all = rows(5);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    let reqs = act(&mut l, &fake, Action::Logger(LoggerCmd::Clear));
    let Some(AppRequest::Confirm(d)) = reqs.first() else {
        panic!("{reqs:?}");
    };
    assert_eq!(d.title, "Clear the log?");
    // Cancel changes nothing.
    let mut cx = ToolCx::default();
    l.on_dialog_with(d.id, false, Some(&fake), &mut cx);
    assert!(fake.take().is_empty());
    assert_eq!(l.table.matched(), Some(5));

    let reqs = act(&mut l, &fake, Action::Logger(LoggerCmd::Clear));
    let Some(AppRequest::Confirm(d)) = reqs.first() else {
        panic!("{reqs:?}");
    };
    l.on_dialog_with(d.id, true, Some(&fake), &mut cx);
    assert!(
        !fake.take().iter().any(|c| matches!(c, Call::Delete(_))),
        "nothing leaves the project"
    );
    l.table.requery(Some(&fake));
    serve(&mut l, &fake, &all);
    assert_eq!((l.table.matched(), l.table.total()), (Some(0), Some(0)));
    assert!(l.cleared());
    // Nothing to clear now.
    let reqs = act(&mut l, &fake, Action::Logger(LoggerCmd::Clear));
    assert_eq!(toasts(&reqs), ["Nothing to clear"]);
    // New requests appear.
    added(&mut l, &fake, &mut all, Instant::now());
    serve(&mut l, &fake, &all);
    assert_eq!(l.table.total(), Some(1));
}

/// A filter that matches nothing does not make the log "empty": Clear
/// still asks (it clears what the filter hides too).
#[test]
fn clear_is_about_the_log_not_the_filter() {
    let all = rows(5);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    act(&mut l, &fake, Action::Search);
    act(&mut l, &fake, Action::Paste("no-such-path".into()));
    act(&mut l, &fake, Action::Confirm);
    serve(&mut l, &fake, &all);
    assert_eq!((l.table.matched(), l.table.total()), (Some(0), Some(5)));
    let reqs = act(&mut l, &fake, Action::Logger(LoggerCmd::Clear));
    assert!(
        matches!(reqs.as_slice(), [AppRequest::Confirm(_)]),
        "{reqs:?}"
    );
    let m = l.row_menu();
    assert_eq!(
        m.item(&Action::Logger(LoggerCmd::Clear))
            .and_then(|i| i.disabled),
        None
    );
}

#[test]
fn sends_take_the_selected_row() {
    let all = rows(6);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    // Nothing selected yet.
    let reqs = act(&mut l, &fake, Action::SendToRitual);
    assert_eq!(toasts(&reqs), ["Select a request first"]);
    // Newest first (playtest B3): row 2 is the second from the bottom.
    act(&mut l, &fake, Action::ScrollBottom);
    act(&mut l, &fake, Action::ScrollUp);
    serve(&mut l, &fake, &all);
    assert_eq!(l.table.selected_id(), Some(HistoryId(2)));

    let reqs = act(&mut l, &fake, Action::SendToRecast);
    match reqs.as_slice() {
        [AppRequest::SendToRecast { request, target }] => {
            assert!(request
                .as_bytes()
                .starts_with(b"GET /api/users/42 HTTP/1.1"));
            assert_eq!(target.host, "shop.test");
        }
        other => panic!("{other:?}"),
    }
    let reqs = act(&mut l, &fake, Action::SendToRitual);
    assert!(matches!(
        reqs.as_slice(),
        [AppRequest::SendToRitual { positions, .. }] if positions.is_empty()
    ));
    let reqs = act(&mut l, &fake, Action::SendToTransmuter);
    match reqs.as_slice() {
        [AppRequest::SendToTransmuter {
            bytes,
            from_transmuter: false,
        }] => assert!(bytes.starts_with(b"GET /api/users/42")),
        other => panic!("{other:?}"),
    }
    let c = l.compare_source(ComparePart::Response);
    assert_eq!(c.map(|c| c.label), Some("Logger #2 · response".into()));
    // From the request editor, Send to Transmuter is the app's (selection).
    l.panes.set_focus(REQUEST);
    let mut cx = ToolCx::default();
    assert_eq!(
        l.handle_with(&Action::SendToTransmuter, Some(&fake), &mut cx),
        Handled::No
    );
    assert!(l.compare_source(ComparePart::Request).is_none());
    assert_eq!(l.focused_editor().map(|f| f.stem), Some("logger-request"));
}

#[test]
fn the_row_menu_has_the_sends_and_the_log_items() {
    let all = rows(4);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    act(&mut l, &fake, Action::ScrollTop);
    serve(&mut l, &fake, &all);
    let m = l.row_menu();
    crate::menu::tests::assert_in_palette(&m);
    for a in [
        Action::SendToRecast,
        Action::SendToRitual,
        Action::SendToTransmuter,
        Action::SendToScry,
        Action::SendResponseToScry,
        Action::CopyAsCurl,
        Action::Logger(LoggerCmd::TogglePause),
        Action::Logger(LoggerCmd::Clear),
    ] {
        let item = m.item(&a).unwrap_or_else(|| panic!("{a:?} missing"));
        assert_eq!(item.disabled, None, "{a:?}");
    }
    assert_eq!(
        m.item(&Action::Logger(LoggerCmd::ShowAll))
            .and_then(|i| i.disabled),
        Some("nothing left out")
    );
}

/// Live traffic at a high rate: rows are placed in O(1) without a query
/// while unfiltered, and coalesce into one debounced refresh while
/// filtered (nothing per row).
#[test]
fn a_burst_of_rows_costs_no_query_per_row() {
    let mut all = rows(10);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    let t0 = Instant::now();
    for _ in 0..10_000 {
        added(&mut l, &fake, &mut all, t0);
    }
    assert!(fake.take().len() <= 2, "unfiltered: placed locally");
    assert_eq!(l.table.matched(), Some(10_010));
    assert!(l.table.cached() <= crate::tools::proxy::table::CACHE_ROWS);

    act(
        &mut l,
        &fake,
        Action::Logger(LoggerCmd::Source(SourceChip::Ritual)),
    );
    serve(&mut l, &fake, &all);
    for _ in 0..10_000 {
        added(&mut l, &fake, &mut all, t0);
    }
    assert!(fake.take().is_empty(), "filtered: waits for the debounce");
    l.table.on_tick(t0 + Duration::from_secs(1), Some(&fake));
    let calls = serve(&mut l, &fake, &all);
    let counts = calls
        .iter()
        .filter(|c| matches!(c, Call::Count(..)))
        .count();
    assert_eq!(counts, 1, "{calls:?}");
    let want = all
        .iter()
        .filter(|r| r.source == ToolSource::Ritual)
        .count();
    assert_eq!(l.table.matched(), Some(want as u64));
}

// ---- rendering ------------------------------------------------------------

fn state_with(l: Logger) -> AppState {
    let mut s = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    s.tools[ToolId::Logger.index()] = Box::new(l);
    s.active = ToolId::Logger.tab();
    s
}

fn mixed() -> (Vec<HistorySummary>, Fake, Logger) {
    let mut all = rows(24);
    all[4].highlight = Some(Highlight::Yellow);
    all[7].status = None;
    all[7].outcome = HistoryOutcome::Failed;
    all[7].response_len = None;
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    act(&mut l, &fake, Action::ScrollTop);
    act(&mut l, &fake, Action::ScrollDown);
    serve(&mut l, &fake, &all);
    (all, fake, l)
}

/// The Logger with 24 rows, its second loaded (ST0.b1 resize test).
pub(crate) fn one_selected() -> Logger {
    mixed().2
}

/// E6: an app state with the Logger active, its second row loaded.
pub(crate) fn one_selected_state() -> AppState {
    state_with(mixed().2)
}

#[test]
fn empty_states_teach() {
    // Nothing logged yet.
    let mut app = App::with_state(state_with(Logger::default()), 80, 24);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("Nothing logged yet"), "{screen}");
    assert!(screen.contains("p pauses logging"), "{screen}");
    insta::assert_snapshot!("logger_empty_80x24", screen);

    // Cleared.
    let all = rows(3);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    l.clear(HistoryId(3), Some(&fake));
    serve(&mut l, &fake, &all);
    let mut app = App::with_state(state_with(l), 80, 24);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("Log cleared"), "{screen}");
    assert!(
        screen.contains("Show cleared and paused requests"),
        "{screen}"
    );
}

// ---- real engine ----------------------------------------------------------

/// A Recast send appears in the Logger with source Recast, and not in
/// Proxy history (G3).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recast_send_is_logged_as_recast() {
    use crate::testkit::{echo_origin, RealEngine};
    use hexe_core::net::Target;
    let mut rig = RealEngine::start().await;
    let origin = echo_origin().await;
    let mut app = App::sized(160, 40);
    app.attach(&rig);
    let req = format!("GET /g3-logger-probe HTTP/1.1\r\nHost: {origin}\r\n\r\n");
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(req.into_bytes()),
        target: Target::new(Scheme::Http, origin.ip().to_string(), origin.port()),
    });
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    app.act(Action::CastRequest);
    app.act(Action::SelectTab(ToolId::Logger.tab()));
    // The lens list cuts the path to its column: `/g3-logger-p…`.
    app.wait_for_screen(&mut rig, "/g3-logger-p").await;
    let screen = app.screen();
    let line = screen
        .lines()
        .find(|l| l.contains("/g3-logger-p") && l.contains("GET"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(line.contains("Recast"), "{line}");

    // The store row is tagged Recast.
    let Some(store) = rig.engine.handle().history().cloned() else {
        panic!("no history store");
    };
    let rows = match store
        .query(HistoryQuery {
            text: Some("g3-logger-probe".into()),
            ..HistoryQuery::default()
        })
        .await
    {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|r| r.source == ToolSource::Recast));

    // Proxy history does not show it.
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.pump(&mut rig, Duration::from_millis(300)).await;
    assert!(!app.screen().contains("/g3-logger-p"), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-100 (QA-90 in the Logger): a right press on an unselected row opens
/// its menu before the record loads; the open menu picks the record up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_row_menu_opened_while_loading_enables_its_items_when_the_record_lands() {
    use crate::testkit::{echo_origin, roundtrip, RealEngine};
    let mut rig = RealEngine::start().await;
    let origin = echo_origin().await;
    let mut app = App::sized(160, 40);
    app.attach(&rig);
    let proxy = rig.proxy_addr().await;
    app.act(Action::SelectTab(ToolId::Logger.tab()));
    for path in ["/qa100-one", "/qa100-two"] {
        let req = format!(
            "GET http://{origin}{path} HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n"
        );
        roundtrip(proxy, req.as_bytes()).await;
        app.wait_for_screen(&mut rig, path).await;
    }
    let (x, y) = app.find_text("/qa100-one");
    app.click(x, y);
    // This row's record is the loaded one, so the other row's is not.
    for _ in 0..crate::testkit::engine::polls(25) {
        let tool = app.state.tools.get(ToolId::Logger.index());
        if tool.is_some_and(|t| {
            crate::tools::sources_of(t.as_ref())
                .compare_source(ComparePart::Request)
                .is_some()
        }) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    let (x, y) = app.find_text("/qa100-two");
    app.right_click(x, y);
    let state = |app: &App, a: &Action| match &app.state.overlay {
        Some(crate::app::Overlay::Menu(m)) => m.item(a).map(|i| i.disabled),
        _ => None,
    };
    assert_eq!(
        state(&app, &Action::SendToScry),
        Some(Some("loading")),
        "built before the record"
    );
    for _ in 0..crate::testkit::engine::polls(25) {
        if state(&app, &Action::SendResponseToScry) == Some(None) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    for a in [
        Action::SendToScry,
        Action::SendResponseToScry,
        Action::SendToTransmuter,
    ] {
        if let Some(s) = state(&app, &a) {
            assert_eq!(s, None, "{a:?} after the record");
        }
    }
    assert_eq!(state(&app, &Action::SendToScry), Some(None));
    // QA-130: the rebuild keeps the app's Findings rows.
    for a in [
        Action::SendToTransmuter,
        Action::Findings(crate::tools::findings::actions::FindingsCmd::CreateFrom),
        Action::Findings(crate::tools::findings::actions::FindingsCmd::AddEvidence),
    ] {
        assert_eq!(state(&app, &a), Some(None), "{a:?} after the record");
    }
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- UX review fixes (docs/ux/logger.md §10) --------------------------------

/// The first row of `screen` containing `needle`.
fn line_with<'a>(screen: &'a str, needle: &str) -> &'a str {
    screen
        .lines()
        .find(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("no {needle:?} in {screen}"))
}

/// #1: at 60×16 the required Status column is whole (Host and URL give
/// way), not clipped to `St`.
#[test]
fn status_column_is_whole_at_60x16() {
    let (_, _, l) = mixed();
    let mut app = App::with_state(state_with(l), 60, 16);
    app.settle();
    let screen = app.screen();
    let header = line_with(&screen, "#▼");
    assert!(header.contains("Status"), "{screen}");
    assert!(header.contains("Host"), "{screen}");
    // The lens names the URL column `Path` (L8).
    assert!(header.contains("Path"), "{screen}");
    // 302 shows in full.
    assert!(screen.contains(" 302 "), "{screen}");
    insta::assert_snapshot!("logger_table_60x16", screen);
}

/// QA-103: at 60×16 with every status/source chip on (none of which drop),
/// the squeezed filter field swaps the long `Filter: ` prefix for the
/// 2-cell `/ ` marker, so the typed text (its tail) stays readable.
#[test]
fn a_squeezed_filter_field_uses_a_compact_prefix_at_60x16() {
    use crate::tools::proxy::actions::{FilterToggle, StatusClass};
    let (_, _, l) = mixed();
    let mut app = App::with_state(state_with(l), 60, 16);
    app.settle();
    for chip in [SourceChip::Proxy, SourceChip::Recast, SourceChip::Ritual] {
        app.act(Action::Logger(LoggerCmd::Source(chip)));
    }
    for sc in [
        StatusClass::Success,
        StatusClass::Redirect,
        StatusClass::ClientError,
        StatusClass::ServerError,
    ] {
        app.act(Action::History(HistoryAction::Filter(
            FilterToggle::Status(sc),
        )));
    }
    app.act(Action::Search);
    app.type_text("abcdef");
    let screen = app.screen();
    let bar = line_with(&screen, "/ ");
    // The compact prefix is used and more than one typed char shows.
    assert!(bar.contains("/ "), "no compact prefix:\n{screen}");
    assert!(!bar.contains("Filter: "), "long prefix kept:\n{screen}");
    assert!(
        bar.contains("def") || bar.contains("cdef") || bar.contains("bcdef"),
        "typed tail not readable:\n{screen}"
    );
}

/// #2: the open, empty filter field shows its whole placeholder at 80×24
/// (chips give way); the first typed character brings them back.
#[test]
fn the_filter_placeholder_is_readable_at_80x24() {
    let (_, _, l) = mixed();
    let mut app = App::with_state(state_with(l), 80, 24);
    app.settle();
    app.act(Action::Search);
    let screen = app.screen();
    // The lens filter row: `/ ` and the placeholder after the lens name.
    let bar = line_with(&screen, "/ text");
    assert!(
        bar.contains("/ text, host: method: status: source:"),
        "{screen}"
    );
    insta::assert_snapshot!("logger_filter_open_80x24", screen);
    app.type_text("a");
    let screen = app.screen();
    let bar = line_with(&screen, "Traffic ▾");
    assert!(bar.contains("proxy"), "chips come back: {screen}");
    assert!(!bar.contains("method:"), "{screen}");
}

/// #3: an active filter is always visible: chips that are on never drop
/// for width (off ones drop first), and the palette-only toggles show as
/// chips while on, clickable to turn off.
#[test]
fn every_active_filter_has_a_visible_chip() {
    let (_, fake, mut l) = mixed();
    for t in [
        FilterToggle::Status(StatusClass::ServerError),
        FilterToggle::HideStatic,
        FilterToggle::HasParams,
        FilterToggle::InScope,
        FilterToggle::MimeNext,
    ] {
        act(&mut l, &fake, Action::History(HistoryAction::Filter(t)));
    }
    act(
        &mut l,
        &fake,
        Action::Logger(LoggerCmd::Source(SourceChip::Scanner)),
    );
    let mime = l
        .table
        .filter
        .value_label(FilterToggle::MimeNext)
        .unwrap_or_default();
    let wants = [
        "5xx",
        "scanner",
        "hide:static",
        "params",
        "scope",
        mime.as_str(),
    ];
    for (w, h) in [(120, 40), (80, 24), (60, 16)] {
        let mut l2 = Logger::default();
        l2.table.filter = l.table.filter.clone();
        let mut app = App::with_state(state_with(l2), w, h);
        app.act(Action::History(HistoryAction::Places)).settle();
        let screen = app.screen();
        // QA-2754: under the lens the on chips that do not fit are counted
        // in one `● +N` chip, and the view menu it opens lists each.
        let line = line_with(&screen, "Traffic ▾");
        // PT-E9.1: the filter field reads the chips' terms (`status:5xx
        // params:yes`); only the chips after it count.
        let bar = line
            .split_once("/ ")
            .and_then(|(_, rest)| rest.split_once("  "))
            .map_or(line, |(_, chips)| chips);
        let shown = wants.iter().filter(|want| bar.contains(**want)).count();
        let folded = wants.len() - shown;
        // The field reads the terms, so every chip may fold into `● +N`.
        assert!(
            shown > 0 || line.contains("/ status:5xx"),
            "{w}x{h}: {screen}"
        );
        if folded > 0 {
            let chip = format!("● +{folded}");
            assert!(bar.contains(&chip), "{w}x{h}: {chip} in {screen}");
            let (x, y) = app.find_text(&chip);
            assert_eq!(
                app.hits().hit(x, y),
                Some(&HitTarget::Button(Box::new(Action::ViewMenu))),
                "{w}x{h}"
            );
            app.click(x, y);
            let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
                panic!("{w}x{h}: no menu\n{}", app.screen());
            };
            let labels: Vec<String> = m
                .entries()
                .iter()
                .filter(|e| matches!(e, crate::menu::Entry::Item(_)))
                .map(|e| e.label().to_owned())
                .collect();
            for want in wants {
                assert!(
                    labels.iter().any(|l| l.contains(want)),
                    "{w}x{h}: {want} in the menu {labels:?}"
                );
            }
        }
        // Off chips gave way first.
        assert!(!bar.contains("2xx"), "{w}x{h}: {screen}");
    }
    // Clicking a filter's row in that menu turns it off (one fewer folded).
    let mut app = App::with_state(state_with(l), 120, 40);
    // The chips stand on the line while the page is away (§19).
    app.act(Action::History(HistoryAction::Places)).settle();
    // The filters that are on: the chips shown plus the folded count.
    let on = |line: &str| {
        let shown = line.matches("● ").count() - line.matches("● +").count();
        let folded = line
            .split("● +")
            .nth(1)
            .and_then(|t| t.split_whitespace().next())
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(0);
        shown + folded
    };
    let before = on(line_with(&app.screen(), "Traffic ▾"));
    assert!(
        line_with(&app.screen(), "Traffic ▾").contains("● +"),
        "{}",
        app.screen()
    );
    let (x, y) = app.find(|t| *t == HitTarget::Button(Box::new(Action::ViewMenu)));
    app.click(x, y);
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu\n{}", app.screen());
    };
    let row = m
        .entries()
        .iter()
        .position(|e| e.label().contains("hide:static"))
        .unwrap_or_else(|| panic!("no hide:static row"));
    let (x, y) = app.find(|t| *t == HitTarget::MenuRow { level: 0, row });
    app.click(x, y);
    let line = line_with(&app.screen(), "Traffic ▾").to_owned();
    assert!(!line.contains("hide:static"), "{line}");
    assert_eq!(on(&line), before - 1, "{line}");
}

/// Playtest B8: the hide list is Proxy history's. The Logger opens with no
/// filter, has no `assets` chip, and the toggle (it is in the palette for
/// every history view) changes nothing here and says so.
#[test]
fn the_logger_has_no_hide_list() {
    let (all, fake, mut l) = mixed();
    assert!(l.table.filter.hide.is_empty() && !l.table.filter.is_active());
    let before = l.table.matched();
    let mut cx = ToolCx::default();
    l.handle_with(
        &Action::History(HistoryAction::Filter(FilterToggle::HideList)),
        Some(&fake),
        &mut cx,
    );
    serve(&mut l, &fake, &all);
    assert!(!l.table.filter.is_active());
    assert_eq!(l.table.matched(), before);
    let mut app = App::with_state(state_with(l), 120, 40);
    app.settle();
    assert!(!app.screen().contains("assets"), "{}", app.screen());
}

/// #13: the scanner and extension chips are hidden while off and no row
/// of theirs was seen.
#[test]
fn late_source_chips_show_only_while_on() {
    let (_, _, l) = mixed();
    let mut app = App::with_state(state_with(l), 200, 60);
    app.settle();
    let screen = app.screen();
    let bar = line_with(&screen, "ritual");
    assert!(!bar.contains("scanner"), "{screen}");
    assert!(!bar.contains("ext"), "{screen}");
}

/// QA-2910: once a scanner row is in the log (live, or in a loaded page)
/// its source chip is on the line, off, like the others; a click on it
/// filters to the scanner's rows. The extension chip stays away while no
/// extension row was seen.
#[test]
fn a_late_source_chip_shows_once_its_tool_has_rows() {
    let scanner = Action::Logger(LoggerCmd::Source(SourceChip::Scanner));
    let has = |app: &App, a: &Action| {
        app.hits()
            .regions()
            .iter()
            .any(|(_, t)| matches!(t, HitTarget::Button(b) if **b == *a))
    };
    // Live: the row arrives while the Logger is open.
    let (mut all, fake, mut l) = mixed();
    assert!(!l.has_rows_from(SourceChip::Scanner));
    let mut probe = row(25);
    probe.source = ToolSource::Scanner;
    all.push(probe.clone());
    l.on_notice(
        &EngineNotice::HistoryAdded {
            summary: Box::new(probe),
            total: all.len() as u64,
        },
        Some(&fake),
        Instant::now(),
    );
    serve(&mut l, &fake, &all);
    assert!(l.has_rows_from(SourceChip::Scanner));
    assert!(!l.has_rows_from(SourceChip::Extension));
    let mut app = App::with_state(state_with(l), 160, 45);
    app.lens();
    // The chips on the line (§19's page lists the tools as rows).
    app.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    let screen = app.screen();
    let bar = line_with(&screen, "ritual");
    assert!(bar.contains("scanner"), "{screen}");
    assert!(!bar.contains("ext"), "{screen}");
    assert!(has(&app, &scanner), "the chip is a button\n{screen}");

    // Loaded: the rows were there before the Logger opened.
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    assert!(l.has_rows_from(SourceChip::Scanner));
    // The chip's action (a click, the palette) filters to the source.
    act(&mut l, &fake, scanner);
    assert!(l.table.filter.sources().contains(&ToolSource::Scanner));
    act(
        &mut l,
        &fake,
        Action::Logger(LoggerCmd::Source(SourceChip::Scanner)),
    );
    serve(&mut l, &fake, &all);
    let mut app = App::with_state(state_with(l), 160, 45);
    app.lens();
    app.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    let screen = app.screen();
    assert!(line_with(&screen, "ritual").contains("scanner"), "{screen}");
}

/// ST0.b1 (the lens home of `pause_copy_and_state`): under the lens the
/// paused state and its count are a warn badge on the context line, the
/// status line offers `p resume`, a click on the badge resumes, and so does
/// `p` from the list.
#[test]
fn the_lens_says_paused_and_resumes_by_badge_and_key() {
    let (all, fake, mut l) = mixed();
    act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
    serve(&mut l, &fake, &all);
    let mut more = all.clone();
    for _ in 0..3 {
        added(&mut l, &fake, &mut more, Instant::now());
    }
    let mut app = App::with_state(state_with(l), 120, 40);
    app.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    let screen = app.screen();
    line_with(&screen, "paused · 3 left out");
    let bar = screen.lines().last().unwrap_or_default();
    assert!(bar.contains("p resume"), "{screen}");
    let warn = app.state.theme.warn;
    let (x, y) = app.find_text("paused · 3 left out");
    for dx in 0..6 {
        assert_eq!(
            app.buffer()[(x + dx, y)].fg,
            warn,
            "paused in warn: {screen}"
        );
    }
    let want = HitTarget::Button(Box::new(Action::Logger(LoggerCmd::TogglePause)));
    assert_eq!(app.hits().hit(x, y), Some(&want), "the badge resumes");
    // The context line says it; the toasts say more.
    let row0 = |app: &App| line_with(&app.screen(), "Traffic ▾").to_owned();
    app.click(x, y);
    assert!(!row0(&app).contains("paused"), "{}", app.screen());
    app.keys("p");
    assert!(row0(&app).contains("paused"), "{}", app.screen());
    app.keys("p");
    assert!(!row0(&app).contains("paused"), "{}", app.screen());
}

#[test]
fn paused_empty_state_says_left_out() {
    let fake = Fake::default();
    let mut all = Vec::new();
    let mut l = loaded(&all, &fake);
    act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
    serve(&mut l, &fake, &all);
    for _ in 0..2 {
        added(&mut l, &fake, &mut all, Instant::now());
    }
    let mut app = App::with_state(state_with(l), 80, 24);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("2 requests left out so far"), "{screen}");
    assert!(!screen.contains("not logged"), "{screen}");
}

/// #10: Proxy history knows when the store has rows from other tools but
/// none from the proxy, so its empty state can point to the Logger.
#[test]
fn proxy_history_knows_other_tools_rows_are_elsewhere() {
    let fake = Fake::default();
    let mut t = HistoryTable::default().with_base(HistoryBase {
        sources: vec![ToolSource::Proxy],
        ..HistoryBase::default()
    });
    t.requery(Some(&fake));
    let mut store: Vec<HistorySummary> = Vec::new();
    let answer = |t: &mut HistoryTable, fake: &Fake, all: &[HistorySummary]| {
        for c in fake.take() {
            match c {
                Call::Count(id, q, at) => {
                    t.on_count(id, &Ok(tally(all, &q, at.as_ref())), Some(fake));
                }
                Call::Query(id, q) => {
                    let tl = tally(all, &q, None);
                    t.on_page(id, &Ok(page_of(all, &q)), Some(&tl), Some(fake));
                }
                _ => {}
            }
        }
    };
    answer(&mut t, &fake, &store);
    assert!(t.surely_empty() && !t.only_outside_base(), "empty store");
    let mut r = row(1);
    r.source = ToolSource::Recast;
    store.push(r.clone());
    t.on_added(&r, 1, Instant::now(), Some(&fake));
    answer(&mut t, &fake, &store);
    assert!(t.surely_empty());
    assert!(t.only_outside_base(), "a Recast row, no proxy rows");
}

/// QA [G3]: Show all right after a resume (its watermark still on the
/// way) shows the paused rows, and the late watermark does not hide them
/// again.
#[test]
fn show_all_while_the_resume_watermark_is_on_its_way() {
    let mut all = rows(3);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
    serve(&mut l, &fake, &all);
    added(&mut l, &fake, &mut all, Instant::now());
    act(&mut l, &fake, Action::Logger(LoggerCmd::TogglePause));
    let reqs = act(&mut l, &fake, Action::Logger(LoggerCmd::ShowAll));
    assert_eq!(toasts(&reqs), ["Showing every logged request"]);
    serve(&mut l, &fake, &all);
    assert!(l.gaps.is_empty() && l.paused.is_none());
    assert!(l.table.base().is_empty());
    assert_eq!(l.table.matched(), Some(4));
}

/// U3: the Logger's lens list folds what is constant across its filtered
/// set — here every row is one host, so Host is a crumb, while Tool (three
/// tools) stays a column; a source filter to one tool folds Tool too.
#[test]
fn the_lens_log_folds_constant_columns() {
    let (mut all, _, mut l) = mixed();
    for r in &mut all {
        r.host = "shop.test".into();
        r.port = 443;
        r.scheme = Scheme::Https;
    }
    let facets = |rows: &[&HistorySummary]| {
        let mut b = hexe_core::history::facets::FacetBuilder::new();
        for r in rows {
            b.push_summary(r);
        }
        b.finish(true, None)
    };
    l.table
        .set_facets_for_test(facets(&all.iter().collect::<Vec<_>>()));
    let cols: Vec<HistoryColumn> = l.folds().iter().map(|f| f.col).collect();
    assert!(cols.contains(&HistoryColumn::Host), "{cols:?}");
    assert!(!cols.contains(&HistoryColumn::Tool), "{cols:?}");
    let recast: Vec<&HistorySummary> = all
        .iter()
        .filter(|r| r.source == ToolSource::Recast)
        .collect();
    l.table.set_facets_for_test(facets(&recast));
    let crumbs = lens_list::crumbs(&l.folds());
    assert!(crumbs.iter().any(|c| c.text == "Recast"), "{crumbs:?}");
    // UX-02-04: the folded crumb gives way before the chips, so it is
    // read where the line has room for it.
    let mut app = App::with_state(state_with(l), 99, 30);
    app.lens();
    let screen = app.screen();
    // UX-02-04: the folded crumb gives way to the chips on a full line;
    // the fold itself (no Host or Tool column) is what holds.
    assert!(
        !screen
            .lines()
            .nth(app.below_bar(1))
            .is_some_and(|t| t.contains("Host")),
        "{screen}"
    );
    assert!(
        !screen
            .lines()
            .nth(app.below_bar(1))
            .is_some_and(|t| t.contains("Tool")),
        "{screen}"
    );
}

/// U5: Traffic › `all` gets the same width levels as `proxy`: the
/// exchange column beside the log from 100 cells (request above response,
/// the exchange header on its line), Tab through the shown panes, Enter /
/// Esc, the `│` drag; under 100 the one column as before.
#[test]
fn the_lens_log_has_the_exchange_column_from_100() {
    let mut app = App::with_state(one_selected_state(), 121, 40);
    app.lens().no_panel();
    // Without the page the exchange stands beside the list.
    app.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    let screen = app.screen();
    let sep = |app: &App| {
        (1..121u16)
            .filter(|&x| {
                (app.state.context_row()..39).all(|y| app.buffer()[(x, y)].symbol() == "│")
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(sep(&app), [58], "{screen}");
    let first = screen
        .lines()
        .nth(app.below_bar(1))
        .unwrap_or_default()
        .to_owned();
    assert!(
        first.contains("│ #23 ") && first.contains("→ Recast"),
        "{first}"
    );
    assert!(screen.contains("─ Request ─"), "{screen}");
    assert!(screen.contains("─ Response ─"), "{screen}");
    let focus = |app: &App| {
        app.state
            .tools
            .get(ToolId::Logger.index())
            .map_or(9, |t| t.panes().focus())
    };
    for want in [REQUEST, RESPONSE, LOG] {
        app.keys("tab").settle();
        assert_eq!(focus(&app), want, "{}", app.screen());
    }
    app.keys("enter").settle();
    assert_eq!(focus(&app), REQUEST);
    app.keys("esc").settle();
    assert_eq!(focus(&app), LOG);
    app.press(58, 10);
    app.drag((58, 10), (62, 10));
    app.release(62, 10);
    app.settle();
    assert_eq!(sep(&app), [62], "{}", app.screen());
    app.resize(80, 24).settle();
    assert!(!app.screen().contains("─ Request"), "{}", app.screen());
}

/// U5 review: the lens log's list/exchange `│` resizes like Proxy's: a drag
/// and the resize keys move it (clamped at the list's minimum), and what
/// persists for `[layout.logger]` is the list ratio, the third value.
#[test]
fn the_lens_log_split_resizes_by_drag_and_key_and_persists() {
    use crate::shell::levels::{list_width, Level, LIST_MIN};
    let mut app = App::with_state(one_selected_state(), 121, 40);
    app.lens().no_panel();
    // Without the page the exchange stands beside the list.
    app.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    let sep = |app: &App| {
        (1..121u16)
            .filter(|&x| {
                (app.state.context_row()..39).all(|y| app.buffer()[(x, y)].symbol() == "│")
            })
            .collect::<Vec<_>>()
    };
    let list = |app: &App| -> Option<u16> {
        let (_, ratio) = app
            .state
            .tools
            .get(ToolId::Logger.index())?
            .resizable()
            .split_persist();
        let ratio = ratio?;
        assert_eq!(ratio.len(), 3, "{ratio:?}");
        Some(list_width(Level::Two, 120, ratio.get(2).copied()) + 1)
    };
    // The first column is the collapsed panel's edge.
    let start = list_width(Level::Two, 120, None) + 1;
    assert_eq!(sep(&app), [start], "{}", app.screen());
    // A drag.
    app.press(start, 10);
    app.drag((start, 10), (start + 10, 10));
    app.release(start + 10, 10);
    app.settle();
    assert_eq!(sep(&app), [start + 10], "{}", app.screen());
    assert_eq!(list(&app), Some(start + 10));
    // The resize keys: grow, then shrink to the clamp.
    app.keys("shift+f11").settle();
    let grown = sep(&app);
    assert!(
        grown.first().is_some_and(|x| *x > start + 10),
        "{grown:?}\n{}",
        app.screen()
    );
    assert_eq!(list(&app), grown.first().copied());
    for _ in 0..40 {
        app.keys("ctrl+f11");
    }
    app.settle();
    assert_eq!(sep(&app), [LIST_MIN + 1], "{}", app.screen());
    assert_eq!(list(&app), Some(LIST_MIN + 1));
}

/// UA2 (SCAN-03 / FINDINGS-03): evidence shown in Traffic lands on its own
/// row, selected and loaded; a mark opens it on that side, highlighted.
#[test]
fn show_in_traffic_selects_the_row_and_marks_the_evidence() {
    use hexe_core::findings::Side;
    let all = rows(6);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    let mut cx = ToolCx::default();
    l.show_in_traffic(
        HistoryId(3),
        None,
        Some((Side::Response, 9..15)),
        Some(&fake),
        &mut cx,
    );
    serve(&mut l, &fake, &all);
    assert_eq!(l.table.selected_id(), Some(HistoryId(3)));
    let rec = l.selected_record().expect("loaded");
    let resp = rec.response.as_ref().expect("response");
    assert!(resp
        .overlays()
        .iter()
        .any(|o| o.span == hexe_core::http::Span::new(9, 15)));
    assert_eq!(l.panes.focus(), RESPONSE);
    // Without a mark it only selects the row (the list keeps focus).
    l.show_in_traffic(HistoryId(5), None, None, Some(&fake), &mut cx);
    serve(&mut l, &fake, &all);
    assert_eq!(l.table.selected_id(), Some(HistoryId(5)));
    assert_eq!(l.panes.focus(), LOG);
}

/// UA2 review: an empty filter clears Traffic's, so a row the filter hid is
/// reached (Findings › Show in Traffic).
#[test]
fn show_in_traffic_with_an_empty_filter_clears_the_one_that_hid_the_row() {
    use hexe_core::findings::Side;
    let all = rows(8);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    l.table.set_text("login", Instant::now());
    l.table.flush_text(Some(&fake));
    serve(&mut l, &fake, &all);
    // Row 3 is `/api/users/42`: hidden by `login`.
    let mut cx = ToolCx::default();
    l.show_in_traffic(
        HistoryId(3),
        Some(""),
        Some((Side::Request, 0..3)),
        Some(&fake),
        &mut cx,
    );
    serve(&mut l, &fake, &all);
    assert!(l.table.filter.text.is_empty());
    assert_eq!(l.table.selected_id(), Some(HistoryId(3)));
    assert_eq!(l.panes.focus(), REQUEST);
}

/// QA-2464: Show in Traffic on a deleted row says it no longer exists (not
/// "not in the current filter") and leaves the filter as it was.
#[test]
fn show_in_traffic_on_a_deleted_row_says_so_and_keeps_the_filter() {
    use hexe_core::findings::Side;
    let mut all = rows(8);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    l.table.set_text("api", Instant::now());
    l.table.flush_text(Some(&fake));
    serve(&mut l, &fake, &all);
    let selected = l.table.selected_id();
    // Row 5 is deleted after the evidence pointed at it.
    all.retain(|r| r.id != HistoryId(5));
    let mut cx = ToolCx::default();
    l.show_in_traffic(
        HistoryId(5),
        Some(""),
        Some((Side::Request, 0..3)),
        Some(&fake),
        &mut cx,
    );
    assert!(cx.take_requests().is_empty());
    serve(&mut l, &fake, &all);
    assert_eq!(l.show_note.as_deref(), Some("#5 no longer exists"));
    assert_eq!(l.table.filter.text, "api", "the filter is left alone");
    assert_eq!(l.table.selected_id(), selected);
    assert!(l.mark.is_none());
    // A row that exists but is hidden still clears the filter and lands.
    l.show_note = None;
    l.show_in_traffic(HistoryId(1), Some(""), None, Some(&fake), &mut cx);
    serve(&mut l, &fake, &all);
    assert!(l.table.filter.text.is_empty());
    assert_eq!(l.table.selected_id(), Some(HistoryId(1)));
}

/// UA2 review: a mark whose row turns out deleted is dropped, so selecting
/// that row later never opens the exchange or moves focus.
#[test]
fn a_mark_for_a_deleted_row_is_dropped() {
    use hexe_core::findings::Side;
    let all = rows(6);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    let mut cx = ToolCx::default();
    l.show_in_traffic(
        HistoryId(4),
        None,
        Some((Side::Response, 0..4)),
        Some(&fake),
        &mut cx,
    );
    for c in fake.take() {
        match c {
            Call::Load(req, _) => l.on_notice(
                &EngineNotice::HistoryRecord {
                    request: req,
                    result: Ok(None),
                },
                Some(&fake),
                Instant::now(),
            ),
            other => fake.push(other),
        }
    }
    serve(&mut l, &fake, &all);
    assert!(l.mark.is_none());
    assert_eq!(l.panes.focus(), LOG);
    // A move drops a pending mark too.
    l.mark = Some((HistoryId(2), Side::Request, 0..1));
    act(&mut l, &fake, Action::ScrollUp);
    assert!(l.mark.is_none());
}

// ---- ST5: drawn from the Traffic tree ---------------------------------------

/// Behaviour unchanged (ST5): in every state the tree's focus path gives
/// the keymap chain the pane chain gave, and every node action resolves.
#[test]
fn the_tree_chain_is_the_pane_chain_and_every_action_resolves() {
    use crate::dispatch::View as TreeView;
    let all = rows(30);
    let fake = Fake::default();
    let mut l = loaded(&all, &fake);
    // The window the list would draw (no frame here).
    l.table.set_view_rows(6, None);
    l.table.select(2, Some(&fake));
    let view = |l: &Logger| TreeView::ported(l.tree());
    let check = |l: &Logger, what: &str| {
        let v = view(l);
        assert_eq!(v.chain(), l.focus_chain(), "{what}");
        assert_eq!(v.tree().problems(), [], "{what}");
        for node in v.tree().preorder() {
            for a in &node.actions {
                assert!(v.resolve(node.id, a.name.as_str()).is_some(), "{what}");
            }
        }
    };
    check(&l, "log");
    l.input = Some(Input::Filter(LineInput::with_text("x")));
    check(&l, "filter typed");
    l.input = None;
    l.traffic.exchange = true;
    for pane in [REQUEST, RESPONSE, LOG] {
        l.panes.set_focus(pane);
        check(&l, &format!("exchange, pane {pane}"));
    }
    let v = view(&l);
    let want = l.table.selected_id().map(hexe_core::tree::NodeKey::History);
    assert!(want.is_some(), "a row is selected");
    assert!(
        v.tree().preorder().any(|n| Some(&n.key) == want.as_ref()),
        "the selected row is a node:\n{}",
        crate::tree::snapshot(v.tree())
    );
}
