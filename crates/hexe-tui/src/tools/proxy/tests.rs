//! Proxy history tests (B7): the table model against a fake engine that
//! answers queries from an in-memory row list, plus rendering snapshots.

use crate::tools::Sources as _;
use std::cell::RefCell;
use std::time::{Duration, Instant, UNIX_EPOCH};

use hexe_core::history::{
    CursorKey, EntryTimings, Highlight, HistoryCursor, HistoryId, HistoryOutcome, HistoryQuery,
    HistoryRecord, HistorySummary, HistoryTally, MimeKind, SortColumn, SortDir, ToolSource,
};
use hexe_core::http::HttpMessage;
use hexe_core::net::Scheme;
use ratatui::backend::TestBackend;
use ratatui::Terminal;

use super::actions::{FilterToggle, HistoryAction, HistoryColumn, StatusClass};
use super::table::{CACHE_ROWS, PAGE};
use super::*;
use crate::action::MouseAt;
use crate::app::AppState;
use crate::engine::notice::Snapshot;
use crate::keymap::Keymap;
use crate::testkit::{assert_styled, App};
use crate::tools::tab::TabId;
use crate::tools::Modal as _;
use crate::tools::{Handled, Lifecycle};

// ---- fake engine ----------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Call {
    Query(RequestId, HistoryQuery, Option<HistoryCursor>),
    Count(RequestId, HistoryQuery, Option<HistoryCursor>),
    Load(RequestId, HistoryId),
    Highlight(HistoryId, Option<Highlight>),
    Comment(HistoryId, Option<String>),
    Delete(Vec<HistoryId>),
    /// U3: a facet read (only the lens list asks).
    Facets(RequestId, HistoryQuery),
}

/// Records every call; [`serve`] answers them from `rows`.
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

    fn queries(calls: &[Call]) -> Vec<&HistoryQuery> {
        calls
            .iter()
            .filter_map(|c| match c {
                Call::Query(_, q, _) => Some(q),
                _ => None,
            })
            .collect()
    }

    fn counts(calls: &[Call]) -> usize {
        calls
            .iter()
            .filter(|c| matches!(c, Call::Count(..)))
            .count()
    }
}

impl HistoryApi for Fake {
    fn query(&self, query: HistoryQuery, at: Option<HistoryCursor>) -> RequestId {
        let id = self.id();
        self.calls.borrow_mut().push(Call::Query(id, query, at));
        id
    }
    fn count(&self, query: HistoryQuery, at: Option<HistoryCursor>) -> RequestId {
        let id = self.id();
        self.calls.borrow_mut().push(Call::Count(id, query, at));
        id
    }
    fn load(&self, hid: HistoryId) -> RequestId {
        let id = self.id();
        self.calls.borrow_mut().push(Call::Load(id, hid));
        id
    }
    fn set_highlight(&self, id: HistoryId, h: Option<Highlight>) {
        self.calls.borrow_mut().push(Call::Highlight(id, h));
    }
    fn set_comment(&self, id: HistoryId, c: Option<String>) {
        self.calls.borrow_mut().push(Call::Comment(id, c));
    }
    fn delete(&self, ids: Vec<HistoryId>) {
        self.calls.borrow_mut().push(Call::Delete(ids));
    }
    fn facets(&self, _slot: u64, query: HistoryQuery) -> Option<RequestId> {
        let id = self.id();
        self.calls.borrow_mut().push(Call::Facets(id, query));
        Some(id)
    }
}

/// A row as the proxy would record it (deterministic times).
fn row(id: i64) -> HistorySummary {
    let paths = [
        "/",
        "/login?next=/account",
        "/api/v1/users/42",
        "/static/app.js",
        "/search?q=hexe",
    ];
    let path = paths[(id as usize) % paths.len()];
    let status = [200u16, 302, 404, 500, 200][(id as usize) % 5];
    let started = UNIX_EPOCH + Duration::from_secs(1_700_000_000 + id as u64);
    HistorySummary {
        id: HistoryId(id),
        source: ToolSource::Proxy,
        exchange_id: Some(id as u64),
        started,
        completed: Some(started + Duration::from_millis(40)),
        timings: EntryTimings {
            total: Some(Duration::from_millis(30 + id as u64)),
            ..EntryTimings::default()
        },
        client_addr: None,
        scheme: if id % 2 == 0 {
            Scheme::Https
        } else {
            Scheme::Http
        },
        host: if id % 3 == 0 {
            "api.example.com".into()
        } else {
            "www.example.com".into()
        },
        port: if id % 2 == 0 { 443 } else { 80 },
        method: if id % 4 == 1 {
            "POST".into()
        } else {
            "GET".into()
        },
        url: path.into(),
        http_version: Some("HTTP/1.1".into()),
        status: Some(status),
        request_len: 120,
        response_len: Some(1000 + id as u64 * 37),
        mime: Some(if path.ends_with(".js") {
            MimeKind::Script
        } else {
            MimeKind::Html
        }),
        media_type: None,
        title: (status == 200).then(|| format!("Page {id}")),
        has_params: path.contains('?'),
        tls: id % 2 == 0,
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

/// Rows matching `q` in its order (only the filters the tests use: text on
/// the URL, status ranges; sorts by id, status or response length; pages by
/// id only).
fn matching<'a>(all: &'a [HistorySummary], q: &HistoryQuery) -> Vec<&'a HistorySummary> {
    let mut v: Vec<&HistorySummary> = all
        .iter()
        .filter(|r| q.text.as_deref().is_none_or(|t| r.url.contains(t)))
        // B8: the hide list, by the store's own rule.
        .filter(|r| !q.hide.hides(r))
        .filter(|r| {
            q.status.is_empty()
                || r.status
                    .is_some_and(|s| q.status.iter().any(|x| x.contains(&s)))
        })
        .collect();
    match q.sort.0 {
        SortColumn::Id => {}
        SortColumn::Status => v.sort_by_key(|r| (r.status.map_or(-1, i32::from), r.id)),
        SortColumn::ResponseLen => v.sort_by_key(|r| (resp_len_key(r), r.id)),
        other => panic!("the fake sorts by id, status and response length only, not {other:?}"),
    }
    if q.sort.1 == SortDir::Desc {
        v.reverse();
    }
    v
}

/// The store's `COALESCE(resp_len, -1)` sort key of `r`.
fn resp_len_key(r: &HistorySummary) -> i64 {
    r.response_len
        .map_or(-1, |l| i64::try_from(l).unwrap_or(i64::MAX))
}

/// The fake's `(sort key, id)` of `r` for `q`'s sort column (id, status or
/// response length, as the store's `COALESCE` of each).
fn fake_key(r: &HistorySummary, q: &HistoryQuery) -> (i64, i64) {
    match q.sort.0 {
        SortColumn::Status => (r.status.map_or(-1, i64::from), r.id.0),
        SortColumn::ResponseLen => (resp_len_key(r), r.id.0),
        _ => (r.id.0, r.id.0),
    }
}

/// A page as the store answers `q`: filters, the keyset cursor compared as
/// `(key, id)` like the store's row value, order, offset and limit.
fn page_of(all: &[HistorySummary], q: &HistoryQuery) -> Vec<HistorySummary> {
    let after = q.after.as_ref().map(|c| match (q.sort.0, &c.key) {
        (SortColumn::Id, _) => (c.id.0, c.id.0),
        (_, CursorKey::Int(k)) => (*k, c.id.0),
        (col, CursorKey::Text(_)) => panic!("the fake has no text keys ({col:?})"),
    });
    let asc = q.sort.1 == SortDir::Asc;
    matching(all, q)
        .into_iter()
        .filter(|r| {
            after.is_none_or(|a| {
                let k = fake_key(r, q);
                if asc {
                    k > a
                } else {
                    k < a
                }
            })
        })
        .skip(q.offset as usize)
        .take(q.limit as usize)
        .cloned()
        .collect()
}

/// What the store's `tally_matching` answers for `all` (`last` is the
/// highest id ever assigned).
fn tally(
    all: &[HistorySummary],
    q: &HistoryQuery,
    at: Option<&HistoryCursor>,
    last: Option<i64>,
) -> HistoryTally {
    let m = matching(all, q);
    HistoryTally {
        matched: m.len() as u64,
        total: all.len() as u64,
        last_id: last.map(HistoryId),
        position: at.and_then(|c| m.iter().position(|r| r.id == c.id).map(|p| p as u64)),
    }
}

/// Answers every outstanding call (repeatedly, as answers cause more).
fn serve(p: &mut Proxy, fake: &Fake, all: &[HistorySummary]) -> Vec<Call> {
    let mut seen = Vec::new();
    let last = all.iter().map(|r| r.id.0).max();
    for _ in 0..20 {
        let calls = fake.take();
        if calls.is_empty() {
            break;
        }
        for c in &calls {
            let notice = match c {
                Call::Count(id, q, at) => EngineNotice::HistoryCount {
                    request: *id,
                    result: Ok(tally(all, q, at.as_ref(), last)),
                },
                Call::Query(id, q, at) => EngineNotice::HistoryPage {
                    request: *id,
                    result: Ok(page_of(all, q)),
                    tally: Some(tally(all, q, at.as_ref(), last)),
                },
                Call::Load(id, hid) => EngineNotice::HistoryRecord {
                    request: *id,
                    result: Ok(all
                        .iter()
                        .find(|r| r.id == *hid)
                        .map(|s| Box::new(record(s)))),
                },
                Call::Facets(id, q) => {
                    let mut b = hexe_core::history::facets::FacetBuilder::new();
                    for r in matching(all, q) {
                        b.push_summary(r);
                    }
                    EngineNotice::HistoryFacets {
                        request: *id,
                        result: Ok(std::sync::Arc::new(b.finish(true, last.map(HistoryId)))),
                    }
                }
                _ => continue,
            };
            p.on_notice(&notice, Some(fake), Instant::now());
        }
        seen.extend(calls);
    }
    seen
}

fn record(s: &HistorySummary) -> HistoryRecord {
    let req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: hexe-test\r\nCookie: session=abc123\r\n\r\n",
        s.method, s.url, s.host
    );
    let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 38\r\n\r\n<html><title>Hello</title>hi</html>\r\n";
    HistoryRecord {
        summary: s.clone(),
        request: HttpMessage::request(req.into_bytes()),
        // A pending row (CQ-5) has no response yet.
        response: (s.outcome != HistoryOutcome::Pending)
            .then(|| HttpMessage::response(resp.as_bytes().to_vec())),
        request_original: None,
    }
}

/// A Proxy showing `all` (count and first window answered), its table
/// sorted `#` **ascending**: the order the Logger still opens with and the
/// one these table tests were written for (newest last, follow at the
/// bottom). The Proxy's own default, newest first (playtest B3), is
/// [`loaded_newest_first`].
fn loaded(all: &[HistorySummary], fake: &Fake) -> Proxy {
    let mut p = Proxy::default();
    p.table = HistoryTable::default().with_base(p.table.base().clone());
    load(p, all, fake)
}

/// A Proxy as it opens — newest first — showing `all`.
fn loaded_newest_first(all: &[HistorySummary], fake: &Fake) -> Proxy {
    load(Proxy::default(), all, fake)
}

/// Answers `p`'s count and first window with `all`.
fn load(mut p: Proxy, all: &[HistorySummary], fake: &Fake) -> Proxy {
    p.table.requery(Some(fake));
    p.on_notice(
        &EngineNotice::Resync(Snapshot {
            history: all.len() as u64,
            ..Snapshot::default()
        }),
        Some(fake),
        Instant::now(),
    );
    serve(&mut p, fake, all);
    p
}

fn act(p: &mut Proxy, fake: &Fake, action: Action) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    p.handle_with(&action, Some(fake), &mut cx);
    cx.take_requests()
}

fn key(c: char) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, Key::Char(c)))
}

// ---- model ----------------------------------------------------------------

#[test]
fn paging_keeps_a_bounded_window_and_uses_keyset_pages() {
    let all = rows(10_000);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    assert_eq!(p.table.matched(), Some(10_000));
    assert!(p.table.cached() <= PAGE as usize);
    // Following, the view opens at the newest row.
    assert_eq!(p.table.offset(), 10_000 - 20);
    assert!(p.table.row(9_999).is_some());
    act(&mut p, &fake, Action::ScrollTop);
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.row(0).map(|r| r.id), Some(HistoryId(1)));

    // Walk down page by page: continuation pages are keyset (`after`),
    // never offset scans, and memory stays bounded.
    let mut keyset = 0;
    for _ in 0..200 {
        act(&mut p, &fake, Action::PageDown);
        let calls = serve(&mut p, &fake, &all);
        for q in Fake::queries(&calls) {
            assert!(q.limit <= PAGE);
            if q.after.is_some() {
                assert_eq!(q.offset, 0);
                keyset += 1;
            }
        }
        assert!(p.table.cached() <= CACHE_ROWS, "{}", p.table.cached());
        let sel = p.table.selected().unwrap_or(0);
        assert_eq!(p.table.selected_row().map(|r| r.id.0), Some(sel as i64 + 1));
    }
    assert!(keyset > 5, "sequential paging used keyset pages: {keyset}");

    // End fetches the tail with the sort reversed from offset 0.
    act(&mut p, &fake, Action::ScrollBottom);
    let calls = serve(&mut p, &fake, &all);
    let tail = Fake::queries(&calls);
    assert_eq!(tail.len(), 1);
    assert_eq!((tail[0].sort.1, tail[0].offset), (SortDir::Desc, 0));
    assert_eq!(
        p.table.selected_row().map(|r| r.id),
        Some(HistoryId(10_000))
    );

    // Scrolling back up from the tail continues backwards by keyset.
    for _ in 0..30 {
        act(&mut p, &fake, Action::PageUp);
        let calls = serve(&mut p, &fake, &all);
        for q in Fake::queries(&calls) {
            if q.after.is_some() {
                assert_eq!(q.sort.1, SortDir::Desc, "prepend reverses the sort");
            }
        }
        let sel = p.table.selected().unwrap_or(0);
        assert_eq!(p.table.selected_row().map(|r| r.id.0), Some(sel as i64 + 1));
    }
    // Home is a fresh page from the top.
    act(&mut p, &fake, Action::ScrollTop);
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_row().map(|r| r.id), Some(HistoryId(1)));
}

#[test]
fn the_wheel_scrolls_without_moving_the_selection() {
    let all = rows(1000);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    act(&mut p, &fake, Action::ScrollTop);
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected(), Some(0));
    for _ in 0..100 {
        p.table.scroll_by(3, Some(&fake));
        serve(&mut p, &fake, &all);
    }
    assert_eq!(p.table.offset(), 300);
    assert_eq!(p.table.selected(), Some(0));
    assert_eq!(p.table.row(300).map(|r| r.id), Some(HistoryId(301)));
}

#[test]
fn live_rows_follow_at_the_newest_end_and_stick_elsewhere() {
    let mut all = rows(5);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    let t0 = Instant::now();
    act(&mut p, &fake, Action::ScrollBottom);
    serve(&mut p, &fake, &all);
    assert!(p.table.follow());

    // Following: the viewport shows the new row, the selection (and the
    // record in the panes) stays on #5 (UX B7 #1).
    all.push(row(6));
    p.on_notice(
        &EngineNotice::HistoryAdded {
            summary: Box::new(row(6)),
            total: 6,
        },
        Some(&fake),
        t0,
    );
    assert_eq!(p.table.matched(), Some(6));
    assert_eq!(p.table.selected_id(), Some(HistoryId(5)));
    assert_eq!(p.table.unseen(), 0);
    serve(&mut p, &fake, &all);
    assert_eq!(
        p.selected_record().map(|l| l.record.summary.id),
        Some(HistoryId(5))
    );

    // Elsewhere (the newest end out of view): selection stays, the badge
    // counts.
    p.table.set_view_rows(3, Some(&fake));
    act(&mut p, &fake, Action::ScrollTop);
    assert!(!p.table.follow());
    all.push(row(7));
    p.on_notice(
        &EngineNotice::HistoryAdded {
            summary: Box::new(row(7)),
            total: 7,
        },
        Some(&fake),
        t0,
    );
    assert_eq!(p.table.selected_id(), Some(HistoryId(1)));
    assert_eq!(p.table.unseen(), 1);
    // The badge jumps to the newest and clears.
    act(&mut p, &fake, Action::History(HistoryAction::Newest));
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_id(), Some(HistoryId(7)));
    assert_eq!(p.table.unseen(), 0);
    assert!(p.table.follow());
}

/// UX B7 #1: following, new rows scroll the viewport while the selected
/// row stays visible; the row that would push it out stops follow and
/// counts on the badge. The selection and the loaded record never change.
#[test]
fn follow_never_moves_the_selection_and_stops_before_hiding_it() {
    let mut all = rows(10);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    p.table.set_view_rows(4, Some(&fake));
    serve(&mut p, &fake, &all);
    act(&mut p, &fake, Action::ScrollBottom);
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_id(), Some(HistoryId(10)));
    assert_eq!(p.table.offset(), 6);
    for id in 11..=16 {
        all.push(row(id));
        p.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(row(id)),
                total: id as u64,
            },
            Some(&fake),
            Instant::now(),
        );
        serve(&mut p, &fake, &all);
        assert_eq!(p.table.selected_id(), Some(HistoryId(10)), "#{id}");
        assert_eq!(
            p.selected_record().map(|l| l.record.summary.id),
            Some(HistoryId(10))
        );
        let s = p.table.selected().unwrap_or(0);
        assert!(
            s >= p.table.offset() && s < p.table.offset() + 4,
            "#{id} visible"
        );
    }
    // #11..#13 scrolled the view; #14 would have hidden #10.
    assert!(!p.table.follow());
    assert_eq!(p.table.offset(), 9);
    assert_eq!(p.table.unseen(), 3);
}

/// UX-01-07 regression: under the lens the list selects its newest row
/// when rows first show (nothing was selected), stays on the newest while
/// rows still arrive, and never moves again once the user has moved.
/// Playtest B3: the Proxy history is newest first, so that row is the top
/// one and the viewport follows there.
#[test]
fn the_lens_list_selects_the_newest_row_until_the_user_moves() {
    let mut all = rows(5);
    let fake = Fake::default();
    let mut p = Proxy::default();
    // The list was drawn (a frame turns this on).
    p.table.set_facets_wanted(true);
    p.table.requery(Some(&fake));
    p.on_notice(
        &EngineNotice::Resync(Snapshot {
            history: all.len() as u64,
            ..Snapshot::default()
        }),
        Some(&fake),
        Instant::now(),
    );
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_id(), Some(HistoryId(5)));
    assert_eq!(p.table.selected(), Some(0), "the newest row is on top");
    assert_eq!(p.table.newest_at_bottom(), Some(false));
    assert!(p.table.follow());
    let arrive = |p: &mut Proxy, all: &mut Vec<HistorySummary>, id: i64| {
        all.push(row(id));
        p.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(row(id)),
                total: id as u64,
            },
            Some(&fake),
            Instant::now(),
        );
        serve(p, &fake, all);
    };
    arrive(&mut p, &mut all, 6);
    assert_eq!(
        p.table.selected_id(),
        Some(HistoryId(6)),
        "still the newest"
    );
    assert_eq!(p.table.selected(), Some(0), "and still on top");
    // Up from the top row has nowhere to go; down is the older row.
    act(&mut p, &fake, Action::ScrollUp);
    assert_eq!(p.table.selected_id(), Some(HistoryId(6)));
    act(&mut p, &fake, Action::ScrollDown);
    assert_eq!(p.table.selected_id(), Some(HistoryId(5)));
    arrive(&mut p, &mut all, 7);
    assert_eq!(p.table.selected_id(), Some(HistoryId(5)), "the user moved");
    assert_eq!(p.table.selected(), Some(2), "it moved down with the rest");
    assert_eq!(p.table.offset(), 0, "the viewport still follows the top");
    assert!(p.table.follow());
    // A list nobody has seen yet: nothing is picked for the user.
    let p = loaded(&rows(5), &Fake::default());
    assert_eq!(p.table.selected_id(), None);
}

/// UX B7 #2: the first move with nothing selected starts from the end it
/// points at.
#[test]
fn the_first_move_up_selects_the_last_visible_row() {
    let all = rows(30);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    act(&mut p, &fake, Action::ScrollUp);
    assert_eq!(p.table.selected_id(), Some(HistoryId(30)));
    let mut p = loaded(&all, &fake);
    act(&mut p, &fake, Action::ScrollDown);
    assert_eq!(
        p.table.selected_id(),
        Some(HistoryId(11)),
        "top visible row"
    );
}

/// UX B7 #7: a filter that hides the selected row clears the panes; the
/// selection comes back by id when the row matches again.
#[test]
fn a_hidden_selection_clears_the_panes_and_comes_back() {
    let all = rows(30);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    act(&mut p, &fake, Action::ScrollTop);
    act(&mut p, &fake, Action::ScrollDown);
    serve(&mut p, &fake, &all);
    // #2 is a 404.
    assert_eq!(p.table.selected_id(), Some(HistoryId(2)));
    let only_2xx = Action::History(HistoryAction::Filter(FilterToggle::Status(
        StatusClass::Success,
    )));
    act(&mut p, &fake, only_2xx.clone());
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_id(), None);
    assert!(p.selected_record().is_none());
    act(&mut p, &fake, only_2xx.clone());
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_id(), Some(HistoryId(2)));
    assert_eq!(p.table.selected(), Some(1));
    assert!(p.selected_record().is_some());

    // Drawn: both panes show their empty state while it is hidden.
    act(&mut p, &fake, only_2xx);
    serve(&mut p, &fake, &all);
    let mut s = state_with(p);
    let (screen, _) = draw(&mut s, 120, 40);
    assert!(screen.contains("No request selected"), "{screen}");
    assert!(screen.contains("No response selected"), "{screen}");
}

#[test]
fn sorted_newest_first_new_rows_land_on_top_and_a_selection_keeps_its_row() {
    let mut all = rows(5);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::SortBy(HistoryColumn::Id)),
    );
    let calls = serve(&mut p, &fake, &all);
    assert!(Fake::queries(&calls)
        .iter()
        .all(|q| q.sort == (SortColumn::Id, SortDir::Desc)));
    assert_eq!(p.table.row(0).map(|r| r.id), Some(HistoryId(5)));
    assert!(p.table.follow(), "newest-first follows by default");

    // Select the third row (#3), then a row arrives on top.
    act(&mut p, &fake, Action::ScrollDown);
    act(&mut p, &fake, Action::ScrollDown);
    act(&mut p, &fake, Action::ScrollDown);
    assert_eq!(p.table.selected_id(), Some(HistoryId(3)));
    all.push(row(6));
    p.on_notice(
        &EngineNotice::HistoryAdded {
            summary: Box::new(row(6)),
            total: 6,
        },
        Some(&fake),
        Instant::now(),
    );
    assert_eq!(p.table.row(0).map(|r| r.id), Some(HistoryId(6)));
    assert_eq!(p.table.selected(), Some(3), "index shifted with its row");
    assert_eq!(p.table.selected_row().map(|r| r.id), Some(HistoryId(3)));
    // Still visible at the top: following goes on, nothing unseen.
    assert!(p.table.follow());
    assert_eq!(p.table.unseen(), 0);
}

/// B7 review finding 2: newest first and not following, a burst larger
/// than a page arrives while filtered; the recount finds the selected row
/// by position and the window is fetched around it.
#[test]
fn a_burst_newest_first_keeps_the_selected_row() {
    let mut all = rows(50);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    p.table.set_view_rows(5, Some(&fake));
    act(&mut p, &fake, Action::History(HistoryAction::ToggleSortDir));
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::Status(
            StatusClass::Success,
        ))),
    );
    serve(&mut p, &fake, &all);
    for _ in 0..8 {
        act(&mut p, &fake, Action::ScrollDown);
    }
    serve(&mut p, &fake, &all);
    let Some(id) = p.table.selected_id() else {
        panic!("a row is selected");
    };
    assert!(!p.table.follow());
    let t0 = Instant::now();
    for n in 51..=1_000 {
        all.push(row(n));
        p.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(row(n)),
                total: n as u64,
            },
            Some(&fake),
            t0,
        );
    }
    p.table.on_tick(t0 + Duration::from_secs(1), Some(&fake));
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_id(), Some(id));
    let s = p.table.selected().unwrap_or(0);
    assert_eq!(p.table.row(s).map(|r| r.id), Some(id));
    assert!(s >= p.table.offset() && s < p.table.offset() + 5, "in view");
    assert_eq!(p.table.unseen(), 380);
}

/// B7 review finding 1: a count that already includes rows whose notices
/// come later; the notices are not counted again and the rows are not
/// shown twice.
#[test]
fn notices_behind_a_count_are_not_counted_twice() {
    let mut all = rows(10);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    // Rows 11 and 12 are stored; a refresh counts and pages them before
    // their notices arrive.
    all.push(row(11));
    all.push(row(12));
    p.table.refresh(Some(&fake));
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.matched(), Some(12));
    for id in [11, 12] {
        p.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(row(id)),
                total: id as u64,
            },
            Some(&fake),
            Instant::now(),
        );
    }
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.matched(), Some(12));
    let ids: Vec<i64> = (0..12)
        .filter_map(|i| p.table.row(i))
        .map(|r| r.id.0)
        .collect();
    assert_eq!(ids, (1..=12).collect::<Vec<_>>());
    assert!(p.table.row(12).is_none());
}

/// B7 re-review finding 1: a page read after more rows were stored than
/// the count saw is placed by its own tally (same snapshot), in a sort
/// with no newest end and fetched from the far end, without a recount.
#[test]
fn a_page_newer_than_the_count_is_placed_by_its_own_tally() {
    let mut all = rows(1_000);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::SortBy(HistoryColumn::Status)),
    );
    serve(&mut p, &fake, &all);
    p.table.select(800, Some(&fake));
    serve(&mut p, &fake, &all);
    let Some(sel) = p.table.selected_id() else {
        panic!("a selection");
    };
    let before = all.clone();
    // 40 rows are stored; the count reads before them, the page after.
    all.extend((1_001..=1_040).map(row));
    p.table.refresh(Some(&fake));
    let calls = fake.take();
    let [Call::Count(id, q, at)] = calls.as_slice() else {
        panic!("one count: {calls:?}");
    };
    p.on_notice(
        &EngineNotice::HistoryCount {
            request: *id,
            result: Ok(tally(&before, q, at.as_ref(), Some(1_000))),
        },
        Some(&fake),
        Instant::now(),
    );
    let calls = fake.take();
    let [Call::Query(id, q, at)] = calls.as_slice() else {
        panic!("one page: {calls:?}");
    };
    assert_eq!(q.sort.1, SortDir::Desc, "fetched from the far end");
    p.on_notice(
        &EngineNotice::HistoryPage {
            request: *id,
            result: Ok(page_of(&all, q)),
            tally: Some(tally(&all, q, at.as_ref(), Some(1_040))),
        },
        Some(&fake),
        Instant::now(),
    );
    let calls = fake.take();
    assert!(
        !calls
            .iter()
            .any(|c| matches!(c, Call::Count(..) | Call::Query(..))),
        "no recount, no refetch: {calls:?}"
    );
    let q = HistoryQuery {
        sort: (SortColumn::Status, SortDir::Asc),
        ..HistoryQuery::default()
    };
    let want: Vec<HistoryId> = matching(&all, &q).iter().map(|r| r.id).collect();
    assert_eq!(p.table.matched(), Some(1_040));
    let mut placed = 0;
    for (i, id) in want.iter().enumerate() {
        if let Some(r) = p.table.row(i as u64) {
            assert_eq!(r.id, *id, "row {i}");
            placed += 1;
        }
    }
    assert_eq!(placed, p.table.cached());
    assert_eq!(
        p.table.selected_id(),
        Some(sel),
        "the selection kept its row"
    );
    let at = want.iter().position(|i| *i == sel).map(|i| i as u64);
    assert_eq!(p.table.selected(), at);
    // The notices of the rows the page counted change nothing.
    for id in 1_001..=1_040 {
        p.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(row(id)),
                total: id as u64,
            },
            Some(&fake),
            Instant::now(),
        );
    }
    assert!(p.deadline().is_none(), "no refresh pending");
    assert!(fake.take().is_empty());
    assert_eq!(p.table.matched(), Some(1_040));
}

#[test]
fn filtered_live_rows_refresh_once_per_burst() {
    let mut all = rows(50);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::Status(
            StatusClass::ClientError,
        ))),
    );
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.matched(), Some(10));
    let t0 = Instant::now();
    for id in 51..=60 {
        all.push(row(id));
        p.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(row(id)),
                total: id as u64,
            },
            Some(&fake),
            t0,
        );
    }
    assert!(fake.take().is_empty(), "nothing until the refresh timer");
    let due = p.deadline().unwrap_or(t0);
    let mut cx = ToolCx::at(None, due);
    let api: Option<&dyn HistoryApi> = Some(&fake);
    p.table.on_tick(due, api);
    p.sync_record(api);
    let calls = serve(&mut p, &fake, &all);
    assert_eq!(Fake::counts(&calls), 1, "one recount for the burst");
    assert_eq!(p.table.matched(), Some(12));
    drop(cx.take_requests());
}

#[test]
fn header_click_sorts_and_again_reverses() {
    let all = rows(30);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::SortBy(HistoryColumn::Status)),
    );
    let calls = fake.take();
    assert_eq!(Fake::counts(&calls), 1);
    assert_eq!(p.table.sort(), (HistoryColumn::Status, SortDir::Asc));
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::SortBy(HistoryColumn::Status)),
    );
    assert_eq!(p.table.sort(), (HistoryColumn::Status, SortDir::Desc));
    match fake.take().as_slice() {
        [Call::Count(_, q, _)] => assert_eq!(q.sort, (SortColumn::Status, SortDir::Desc)),
        other => panic!("{other:?}"),
    }
    // TLS has no store sort: a toast, no query.
    let mut cx = ToolCx::default();
    p.handle_with(
        &Action::History(HistoryAction::SortBy(HistoryColumn::Tls)),
        Some(&fake),
        &mut cx,
    );
    assert!(fake.take().is_empty());
    assert!(
        matches!(cx.take_requests().as_slice(), [AppRequest::Toast(t, _)] if t.contains("TLS"))
    );
    // Keyboard: next column, reverse.
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::SortNextColumn),
    );
    assert_eq!(p.table.sort(), (HistoryColumn::Length, SortDir::Asc));
    act(&mut p, &fake, Action::History(HistoryAction::ToggleSortDir));
    assert_eq!(p.table.sort(), (HistoryColumn::Length, SortDir::Desc));
}

/// QA-2931: an explicit re-sort (a header click) shows the new order from
/// its start. Before the fix the table re-found the previously selected
/// row in the new order and parked the viewport on it, so an unfiltered
/// sort by Size showed the middle of the list (rows near the selected
/// row's size) and looked like it ordered only part of the list; a filter
/// that hid the selected row showed the top, which is why the filtered
/// sort looked right.
#[test]
fn qa2931_a_header_resort_shows_the_new_order_from_its_start() {
    // Sizes deliberately uncorrelated with ids: row 1 is the 20 MB one.
    let all: Vec<HistorySummary> = (1..=500)
        .map(|id| {
            let mut r = row(id);
            r.response_len = Some(if id == 1 {
                20_000_000
            } else {
                1000 + (id as u64 % 7) * 100
            });
            r
        })
        .collect();
    let fake = Fake::default();
    let mut p = loaded_newest_first(&all, &fake);
    // A row is selected, as the opened list does (UX-01-07).
    p.table.select(10, Some(&fake));
    serve(&mut p, &fake, &all);
    assert!(p.table.selected_id().is_some());

    // First click: Size ascending — the smallest row first, from the top.
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::SortBy(HistoryColumn::Length)),
    );
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.sort(), (HistoryColumn::Length, SortDir::Asc));
    assert_eq!(
        p.table.offset(),
        0,
        "the viewport starts at the top of the new order"
    );
    let smallest = all.iter().map(resp_len_key).min().unwrap();
    assert_eq!(
        p.table.row(0).map(resp_len_key),
        Some(smallest),
        "the first row is the smallest response"
    );

    // Second click: descending — the 20 MB row first.
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::SortBy(HistoryColumn::Length)),
    );
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.sort(), (HistoryColumn::Length, SortDir::Desc));
    assert_eq!(p.table.offset(), 0);
    assert_eq!(
        p.table.row(0).map(|r| r.id),
        Some(HistoryId(1)),
        "the largest response is the first row"
    );
}

/// QA-24: the open filter field offers `Enter apply` beside `Esc cancel`
/// (docs/ux/proxy-history.md §8), so the user knows Enter keeps the filter.
#[test]
fn open_filter_hints_offer_enter_apply() {
    let all = rows(5);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    act(&mut p, &fake, Action::Search);
    let hints = p.hints();
    assert!(
        hints
            .iter()
            .any(|h| h.action == Action::Confirm && h.verb == "apply" && h.typed),
        "no Enter apply hint: {hints:?}"
    );
    assert!(
        hints
            .iter()
            .any(|h| h.action == Action::Cancel && h.verb == "cancel"),
        "no Esc cancel hint: {hints:?}"
    );
}

#[test]
fn filter_typing_is_debounced_into_one_query() {
    let all = rows(40);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    act(&mut p, &fake, Action::Search);
    assert_eq!(
        p.focus_chain(),
        [
            Context::TextInput,
            Context::List,
            Context::History,
            Context::Proxy
        ]
    );
    let t0 = Instant::now();
    for (i, c) in "login".chars().enumerate() {
        let mut cx = ToolCx::at(None, t0 + Duration::from_millis(40 * i as u64));
        p.handle_with(&key(c), Some(&fake), &mut cx);
    }
    assert!(fake.take().is_empty(), "no query while typing");
    let last = t0 + Duration::from_millis(160);
    assert_eq!(p.deadline(), Some(last + table::FILTER_DEBOUNCE));
    p.table
        .on_tick(last + Duration::from_millis(100), Some(&fake));
    assert!(fake.take().is_empty(), "still inside the debounce");
    p.table.on_tick(last + table::FILTER_DEBOUNCE, Some(&fake));
    let calls = fake.take();
    match calls.as_slice() {
        [Call::Count(_, q, _)] => assert_eq!(q.text.as_deref(), Some("login")),
        other => panic!("{other:?}"),
    }
    for c in calls {
        if let Call::Count(id, q, at) = c {
            p.on_notice(
                &EngineNotice::HistoryCount {
                    request: id,
                    result: Ok(tally(&all, &q, at.as_ref(), Some(40))),
                },
                Some(&fake),
                Instant::now(),
            );
        }
    }
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.matched(), Some(8));
    // Esc returns to the table and restores the filter the field opened
    // with (UX B7 #4): the live preview is undone.
    act(&mut p, &fake, Action::Cancel);
    assert_eq!(
        p.focus_chain(),
        [Context::List, Context::History, Context::Proxy]
    );
    assert_eq!(p.table.filter.text, "");
    let calls = serve(&mut p, &fake, &all);
    assert_eq!(Fake::counts(&calls), 1, "the old filter again");
    assert_eq!(p.table.matched(), Some(40));
    // Enter applies at once (no wait for the timer) and keeps the text.
    act(&mut p, &fake, Action::Search);
    for c in "logi".chars() {
        act(&mut p, &fake, key(c));
    }
    act(
        &mut p,
        &fake,
        Action::Key(KeyChord::new(Mods::NONE, Key::Enter)),
    );
    assert_eq!(Fake::counts(&fake.take()), 1);
    assert_eq!(p.table.filter.text, "logi");
    // Blur (Tab) keeps the text too; Esc after reopening restores it.
    act(&mut p, &fake, Action::Search);
    act(&mut p, &fake, key('n'));
    act(&mut p, &fake, Action::FocusNext);
    assert!(p.input.is_none());
    assert_eq!(p.table.filter.text, "login");
    act(&mut p, &fake, Action::FocusPrev);
    act(&mut p, &fake, Action::Search);
    act(&mut p, &fake, key('x'));
    act(&mut p, &fake, Action::Cancel);
    assert_eq!(p.table.filter.text, "login");
}

/// UX B7 #4: the comment field saves on Enter and on blur, and Esc
/// discards.
#[test]
fn the_comment_field_saves_on_enter_and_blur_and_esc_discards() {
    let all = rows(5);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    act(&mut p, &fake, Action::ScrollTop);
    serve(&mut p, &fake, &all);
    act(&mut p, &fake, Action::History(HistoryAction::Comment));
    act(&mut p, &fake, key('a'));
    act(&mut p, &fake, Action::Cancel);
    assert!(fake.take().is_empty(), "Esc discards");
    act(&mut p, &fake, Action::History(HistoryAction::Comment));
    act(&mut p, &fake, key('b'));
    act(&mut p, &fake, Action::FocusNext);
    assert_eq!(fake.take(), [Call::Comment(HistoryId(1), Some("b".into()))]);
    assert_eq!(
        p.table
            .selected_row()
            .and_then(|r| r.comment.clone())
            .as_deref(),
        Some("b")
    );
}

/// UX B7 #3: `h` / `H` cycle the highlight both ways through none.
#[test]
fn highlight_cycles_both_ways() {
    let all = rows(3);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    act(&mut p, &fake, Action::ScrollTop);
    serve(&mut p, &fake, &all);
    act(&mut p, &fake, Action::History(HistoryAction::HighlightPrev));
    assert_eq!(
        fake.take(),
        [Call::Highlight(HistoryId(1), Some(Highlight::Gray))]
    );
    act(&mut p, &fake, Action::History(HistoryAction::HighlightNext));
    assert_eq!(fake.take(), [Call::Highlight(HistoryId(1), None)]);
    act(&mut p, &fake, Action::History(HistoryAction::HighlightNext));
    act(&mut p, &fake, Action::History(HistoryAction::HighlightPrev));
    assert_eq!(
        fake.take(),
        [
            Call::Highlight(HistoryId(1), Some(Highlight::Red)),
            Call::Highlight(HistoryId(1), None)
        ]
    );
}

/// G1/B6: the scope filter is live: it asks the store for in-scope rows
/// (the store reads the shared scope), and a scope change queries again.
#[test]
fn the_scope_filter_queries_in_scope_rows() {
    let all = rows(3);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    let reqs = act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::InScope)),
    );
    assert!(reqs.is_empty(), "{reqs:?}");
    assert!(p.table.filter.is_active());
    let calls = fake.take();
    assert!(
        matches!(calls.as_slice(), [Call::Count(_, q, _)] if q.in_scope_only),
        "{calls:?}"
    );
    p.on_notice(&EngineNotice::ScopeChanged, Some(&fake), Instant::now());
    assert!(fake
        .take()
        .iter()
        .any(|c| matches!(c, Call::Count(_, q, _) if q.in_scope_only)));
    // Off: a scope change does not query.
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::InScope)),
    );
    fake.take();
    p.on_notice(&EngineNotice::ScopeChanged, Some(&fake), Instant::now());
    assert!(fake.take().is_empty());
}

#[test]
fn send_to_recast_carries_the_selected_request_and_its_target() {
    let all = rows(10);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    // Nothing selected: the app's own "nothing to send" toast.
    let mut cx = ToolCx::default();
    assert_eq!(
        p.handle_with(&Action::SendToRecast, Some(&fake), &mut cx),
        Handled::No
    );

    act(&mut p, &fake, Action::ScrollTop);
    act(&mut p, &fake, Action::ScrollDown);
    // Still loading: says so.
    let reqs = act(&mut p, &fake, Action::SendToRecast);
    assert!(matches!(reqs.as_slice(), [AppRequest::Toast(t, _)] if t.contains("loading")));
    serve(&mut p, &fake, &all);
    let reqs = act(&mut p, &fake, Action::SendToRecast);
    match reqs.as_slice() {
        [AppRequest::SendToRecast { request, target }] => {
            assert!(request
                .as_bytes()
                .starts_with(b"GET /api/v1/users/42 HTTP/1.1\r\n"));
            assert_eq!(target.host, "www.example.com");
            assert_eq!((target.scheme, target.port), (Scheme::Https, 443));
        }
        other => panic!("{other:?}"),
    }
    // Copy URL and curl go to the clipboard request.
    match act(&mut p, &fake, Action::CopyUrl).as_slice() {
        [AppRequest::Copy { text, .. }] => {
            assert_eq!(text, "https://www.example.com/api/v1/users/42")
        }
        other => panic!("{other:?}"),
    }
    match act(&mut p, &fake, Action::CopyAsCurl).as_slice() {
        [AppRequest::Copy { text, .. }] => {
            assert!(text.starts_with("curl"), "{text}");
            assert!(
                text.contains("https://www.example.com/api/v1/users/42"),
                "{text}"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn highlight_comment_and_delete_go_to_the_engine() {
    let all = rows(10);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    act(&mut p, &fake, Action::ScrollDown);
    serve(&mut p, &fake, &all);
    act(&mut p, &fake, Action::History(HistoryAction::HighlightNext));
    assert_eq!(
        fake.take(),
        [Call::Highlight(HistoryId(1), Some(Highlight::Red))]
    );
    assert_eq!(
        p.table.row(0).and_then(|r| r.highlight),
        Some(Highlight::Red)
    );

    act(&mut p, &fake, Action::History(HistoryAction::Comment));
    assert_eq!(p.focus_chain()[0], Context::TextInput);
    for c in "admin".chars() {
        act(&mut p, &fake, key(c));
    }
    act(
        &mut p,
        &fake,
        Action::Key(KeyChord::new(Mods::NONE, Key::Enter)),
    );
    assert_eq!(
        fake.take(),
        [Call::Comment(HistoryId(1), Some("admin".into()))]
    );
    assert_eq!(
        p.table.row(0).and_then(|r| r.comment.clone()).as_deref(),
        Some("admin")
    );

    // Delete asks first; cancelling does nothing.
    let reqs = act(&mut p, &fake, Action::History(HistoryAction::Delete));
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}");
    };
    let mut cx = ToolCx::default();
    p.on_dialog(d.id, false, &mut cx);
    assert!(fake.take().is_empty());
    assert!(p.pending_delete.is_empty());
}

#[test]
fn clicks_select_rows_and_double_click_opens_the_request() {
    let all = rows(10);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    let at = |row| MouseAt {
        column: 5,
        row: 5,
        target: Some(HitTarget::Row {
            tool: TabId(1),
            pane: HISTORY,
            row,
        }),
        mods: Mods::NONE,
    };
    act(&mut p, &fake, Action::Click(at(4)));
    assert_eq!(p.table.selected_id(), Some(HistoryId(5)));
    assert_eq!(p.panes().focus(), HISTORY);
    act(&mut p, &fake, Action::DoubleClick(at(4)));
    assert_eq!(p.panes().focus(), REQUEST);
    assert!(matches!(
        fake.take().as_slice(),
        [Call::Load(_, HistoryId(5))]
    ));
}

#[test]
fn errors_are_kept_and_stale_answers_ignored() {
    let all = rows(10);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    // An answer to a request that is not in flight changes nothing.
    p.on_notice(
        &EngineNotice::HistoryPage {
            request: 9999,
            result: Ok(rows(3)),
            tally: None,
        },
        Some(&fake),
        Instant::now(),
    );
    assert_eq!(p.table.matched(), Some(10));
    p.table.requery(Some(&fake));
    let calls = fake.take();
    if let [Call::Count(id, ..)] = calls.as_slice() {
        p.on_notice(
            &EngineNotice::HistoryCount {
                request: *id,
                result: Err("history database is locked".into()),
            },
            Some(&fake),
            Instant::now(),
        );
    }
    assert_eq!(p.table.error(), Some("history database is locked"));
}

// ---- rendering ------------------------------------------------------------

fn state_with(p: Proxy) -> AppState {
    let mut s = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    s.proxy.history = Some(20);
    s.tools[ToolId::Proxy.index()] = Box::new(p);
    s
}

fn draw(state: &mut AppState, w: u16, h: u16) -> (String, HitMap) {
    let mut term = match Terminal::new(TestBackend::new(w, h)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    let mut hits = HitMap::new();
    // Twice: the second frame uses the layout feedback of the first.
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

fn twenty() -> (Vec<HistorySummary>, Fake, Proxy) {
    let all = twenty_summaries();
    let fake = Fake::default();
    let p = loaded(&all, &fake);
    (all, fake, p)
}

/// The twenty rows of [`twenty`].
fn twenty_summaries() -> Vec<HistorySummary> {
    let mut all = rows(20);
    all[2].highlight = Some(Highlight::Green);
    all[3].comment = Some("check this".into());
    all[6].status = None;
    all[6].outcome = HistoryOutcome::Failed;
    all[6].response_len = None;
    all[6].mime = None;
    all
}

/// [`twenty`] as the Proxy opens: newest first (playtest B3).
fn twenty_newest_first() -> (Vec<HistorySummary>, Fake, Proxy) {
    let all = twenty_summaries();
    let fake = Fake::default();
    let p = loaded_newest_first(&all, &fake);
    (all, fake, p)
}

#[test]
fn table_snapshots_at_three_sizes() {
    // Migrated to the A8 testkit driver: one app, resized.
    let (_, _, p) = twenty();
    let mut app = App::with_state(state_with(p), 80, 24);
    for (w, h) in [(80, 24), (120, 40), (200, 60)] {
        app.resize(w, h).settle();
        let screen = app.screen();
        let hits = app.hits();
        insta::assert_snapshot!(format!("history_table_{w}x{h}"), screen);
        // Headers are sort buttons; rows are row targets.
        let sort_url = HitTarget::Button(Box::new(Action::History(HistoryAction::SortBy(
            HistoryColumn::Url,
        ))));
        let mut found = (false, false);
        for y in 0..h {
            for x in 0..w {
                match hits.hit(x, y) {
                    Some(t) if *t == sort_url => found.0 = true,
                    Some(HitTarget::Row { .. }) => found.1 = true,
                    _ => {}
                }
            }
        }
        assert_eq!(found, (true, true), "{w}x{h}");
    }
}

#[test]
fn filter_bar_snapshot() {
    let (all, fake, mut p) = twenty();
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::Status(
            StatusClass::Success,
        ))),
    );
    serve(&mut p, &fake, &all);
    act(&mut p, &fake, Action::Search);
    for c in "search".chars() {
        act(&mut p, &fake, key(c));
    }
    p.table.flush_text(Some(&fake));
    serve(&mut p, &fake, &all);
    let mut s = state_with(p);
    let (screen, _) = draw(&mut s, 80, 24);
    // The context line: the chip's term, the typed word after it (the
    // field opens with a space after a term; PT-E9.1) and the count.
    assert!(screen.contains("/ status:2xx search"), "{screen}");
    assert!(screen.contains("4 of 20"), "{screen}");
    insta::assert_snapshot!("history_filter_bar_80x24", screen);
}

/// The second row selected with its record loaded.
fn second_row_selected() -> Proxy {
    let (all, fake, mut p) = twenty();
    act(&mut p, &fake, Action::ScrollTop);
    act(&mut p, &fake, Action::ScrollDown);
    serve(&mut p, &fake, &all);
    p
}

/// PROXY-1: a response too large to hold is marked incomplete although its
/// exchange completed; a whole one is not.
#[test]
fn a_truncated_response_is_marked_incomplete_whatever_the_outcome() {
    for truncated in [false, true] {
        let mut all = twenty_summaries();
        all[1].response_truncated = truncated;
        assert_eq!(all[1].outcome, HistoryOutcome::Completed);
        let fake = Fake::default();
        let mut p = loaded(&all, &fake);
        act(&mut p, &fake, Action::ScrollTop);
        act(&mut p, &fake, Action::ScrollDown);
        serve(&mut p, &fake, &all);
        assert_eq!(p.table.selected_id(), Some(HistoryId(2)));
        let (screen, _) = draw(&mut state_with(p), 200, 50);
        assert!(screen.contains("Response"), "{screen}");
        assert_eq!(
            screen.contains("Response · incomplete"),
            truncated,
            "{screen}"
        );
    }
}

/// E6: the history state with the second row's response in the Render
/// view, showing `r`.
pub(crate) fn rendering_state(r: std::sync::Arc<hexe_core::render::Rendered>) -> AppState {
    let mut p = second_row_selected();
    let Some(msg) = p.loaded.as_ref().and_then(|l| l.record.response.clone()) else {
        panic!("a response");
    };
    p.render
        .show_for_test(&msg, crate::render_view::State::Ready(r));
    state_with(p)
}

/// Twenty rows, none selected, for status-bar tests elsewhere (V0 #17).
/// As the Proxy opens: newest first, #20 on top (playtest B3).
pub(crate) fn twenty_rows() -> Proxy {
    twenty_newest_first().2
}

/// Twenty rows, the second from the top selected (so the row menu is
/// enabled), for status-bar tests elsewhere (V0 #17). As the Proxy opens:
/// newest first (playtest B3), so that row is #19.
pub(crate) fn twenty_rows_one_selected() -> Proxy {
    let (all, fake, mut p) = twenty_newest_first();
    act(&mut p, &fake, Action::ScrollTop);
    act(&mut p, &fake, Action::ScrollDown);
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_id(), Some(HistoryId(19)));
    p
}

/// Playtest B3: the Proxy history opens newest first. The newest row is
/// the top row, the viewport follows there, `#` descending is the order
/// "select newest" comes back to, and the Logger's table keeps ascending.
#[test]
fn the_proxy_history_opens_newest_first_and_follows_at_the_top() {
    use hexe_core::history::SortDir;
    let fresh = Proxy::default();
    assert_eq!(fresh.table.sort(), (HistoryColumn::Id, SortDir::Desc));
    assert_eq!(fresh.table.default_sort(), fresh.table.sort());
    assert_eq!(
        HistoryTable::default().sort(),
        (HistoryColumn::Id, SortDir::Asc),
        "the shared default (Logger, Target contents) is unchanged"
    );

    let mut all = rows(30);
    let fake = Fake::default();
    let mut p = loaded_newest_first(&all, &fake);
    p.table.set_view_rows(5, Some(&fake));
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.newest_at_bottom(), Some(false));
    assert!(p.table.follow());
    assert_eq!(p.table.offset(), 0);
    assert_eq!(p.table.row(0).map(|r| r.id), Some(HistoryId(30)));
    assert_eq!(p.table.row(29).map(|r| r.id), Some(HistoryId(1)));
    let mut next = 31;
    let mut arrive = |p: &mut Proxy, all: &mut Vec<HistorySummary>| {
        all.push(row(next));
        p.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(row(next)),
                total: next as u64,
            },
            Some(&fake),
            Instant::now(),
        );
        serve(p, &fake, all);
        next += 1;
    };
    // Following: a new row lands on top and the viewport stays there.
    arrive(&mut p, &mut all);
    assert_eq!(p.table.row(0).map(|r| r.id), Some(HistoryId(31)));
    assert_eq!((p.table.offset(), p.table.unseen()), (0, 0));
    assert!(p.table.follow());
    // A selected row keeps its id while rows arrive above it; once the next
    // row would push it out of view, follow stops and the badge counts.
    act(&mut p, &fake, Action::ScrollTop);
    act(&mut p, &fake, Action::ScrollDown);
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_id(), Some(HistoryId(30)));
    for _ in 0..3 {
        arrive(&mut p, &mut all);
    }
    assert_eq!(p.table.selected_id(), Some(HistoryId(30)));
    assert_eq!(p.table.selected(), Some(4), "the last visible row");
    assert!(p.table.follow());
    arrive(&mut p, &mut all);
    assert_eq!(p.table.selected_id(), Some(HistoryId(30)));
    assert!(!p.table.follow(), "the selection is not scrolled away");
    assert_eq!(p.table.unseen(), 1);
    // The badge's action selects the newest row, on top, and follows again.
    act(&mut p, &fake, Action::History(HistoryAction::Newest));
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_id(), Some(HistoryId(35)));
    assert_eq!((p.table.selected(), p.table.offset()), (Some(0), 0));
    assert!(p.table.follow());
    assert_eq!(p.table.unseen(), 0);
    // From a sort with no newest end it comes back to # descending.
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::SortBy(HistoryColumn::Status)),
    );
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.sort().0, HistoryColumn::Status);
    act(&mut p, &fake, Action::History(HistoryAction::Newest));
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.sort(), (HistoryColumn::Id, SortDir::Desc));
    assert_eq!(p.table.selected_id(), Some(HistoryId(35)));
    assert_eq!(p.table.selected(), Some(0));
    // Reversing gives # ascending for the session: newest at the bottom.
    act(&mut p, &fake, Action::History(HistoryAction::ToggleSortDir));
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.sort(), (HistoryColumn::Id, SortDir::Asc));
    assert_eq!(p.table.newest_at_bottom(), Some(true));
}

// Migrated to the A8 testkit driver.
#[test]
fn message_pane_snapshot() {
    let mut app = App::with_state(state_with(second_row_selected()), 120, 40);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("GET /api/v1/users/42 HTTP/1.1"), "{screen}");
    assert!(screen.contains("HTTP/1.1 200 OK"), "{screen}");
    insta::assert_snapshot!("history_message_120x40", screen);
}

/// R2: Alt+R (from the history list) and the chips switch the Response
/// pane between the editor and the Render view; without an engine the
/// view says so. Render actions with no row selected toast instead.
#[test]
fn response_render_chips_by_key_and_mouse() {
    use crate::render_view::RenderCmd;
    let mut app = App::with_state(state_with(second_row_selected()), 120, 40);
    app.settle();
    assert!(app.screen().contains("HTTP/1.1 200 OK"));
    app.keys("alt+r");
    let screen = app.screen();
    assert!(screen.contains("Render unavailable"), "{screen}");
    assert!(
        !screen.contains("HTTP/1.1 200 OK"),
        "editor hidden: {screen}"
    );
    insta::assert_snapshot!("history_render_120x40", screen);
    // The Raw chip brings the editor back; the Render chip the view (the
    // lens rule's view chips).
    let raw = Action::Intercept(InterceptCmd::PaneView {
        response: true,
        view: crate::action::ViewCmd::Raw,
    });
    let (x, y) = app.find(|t| *t == HitTarget::Button(Box::new(raw.clone())));
    app.click(x, y);
    assert!(app.screen().contains("HTTP/1.1 200 OK"));
    let (x, y) =
        app.find(|t| *t == HitTarget::Button(Box::new(Action::Render(RenderCmd::ShowRender))));
    app.click(x, y);
    assert!(app.screen().contains("Render unavailable"));
    // Focus on the Response pane (a click in it): no editor to copy from
    // while rendering.
    let (x, y) = app.find_text("Render unavailable");
    app.click(x, y);
    assert!(app
        .state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .is_none());
}

/// UX R3 request 7: a 640×480 PNG in half blocks in Proxy history's
/// Response pane at 80×24 (a thumbnail in 5 rows).
#[test]
fn render_picture_in_history_80x24() {
    let mut p = second_row_selected();
    let Some(msg) = p.selected_record().and_then(|l| l.record.response.clone()) else {
        panic!("a response");
    };
    p.render.show_for_test(
        &msg,
        crate::render_view::State::Ready(std::sync::Arc::new(crate::render_view::picture_render(
            640, 480,
        ))),
    );
    let mut app = App::with_state(state_with(p), 80, 24);
    app.settle();
    // One column at 80 cells: Enter opens the exchange.
    app.keys("enter");
    let hits = app.hits().clone();
    crate::render_view::image::encode_all(&mut app.state.images, &hits);
    app.state.dirty = true;
    app.settle();
    let screen = app.screen();
    assert!(screen.contains('▀'), "{screen}");
    insta::assert_snapshot!("history_render_picture_80x24", screen);
}

/// UX R2 request 2: in Render, every notice is its own wrapped row above
/// the output (warnings, then the muted build note); nothing is cut to
/// `⚠ Content… (+1)` in the header.
#[test]
fn render_ready_with_two_notices_80x24() {
    let mut p = second_row_selected();
    let Some(msg) = p.selected_record().and_then(|l| l.record.response.clone()) else {
        panic!("a response");
    };
    p.render.show_for_test(
        &msg,
        crate::render_view::State::Ready(std::sync::Arc::new(crate::render_view::two_notices())),
    );
    let mut app = App::with_state(state_with(p), 80, 24);
    app.settle();
    // One column at 80 cells: Enter opens the exchange.
    app.keys("enter");
    let screen = app.screen();
    assert!(screen.contains("⚠ Content-Type says"), "{screen}");
    assert!(screen.contains("⚠ Decoding stopped"), "{screen}");
    assert!(!screen.contains("(+1)"), "{screen}");
    insta::assert_snapshot!("history_render_notices_80x24", screen);
}

/// UX R2 request 5: in a tool without a Render view, Alt+R / Alt+N say
/// where Render is.
#[test]
fn render_actions_in_a_tool_without_a_render_view() {
    let mut app = App::sized(100, 30);
    app.state.apply(Action::SelectTab(ToolId::Transmuter.tab()));
    app.settle();
    app.keys("alt+n");
    assert!(
        app.screen().contains(crate::render_view::NO_RENDER_VIEW),
        "{}",
        app.screen()
    );
}

/// R2: with nothing selected, Render actions explain themselves.
#[test]
fn render_actions_without_a_response_toast() {
    let mut app = App::with_state(state_with(Proxy::default()), 80, 24);
    app.settle();
    app.keys("alt+r");
    assert!(
        app.screen().contains("No response here to render"),
        "{}",
        app.screen()
    );
}

/// Style-aware (A8, QA A4 #7): the focused list's border, the selected
/// row, a user highlight and the status colours, by theme token.
#[test]
fn styled_history_selection() {
    let mut app = App::with_state(state_with(second_row_selected()), 100, 30);
    app.settle();
    assert_styled!(app, "history_selection");
    // Focus moves to the request editor: its border takes `border_focus`.
    app.keys("tab");
    assert_styled!(app, "history_request_focused");
}

/// A6 (theme.md §5, §8): 16 colours and no colour. The selected row is
/// reverse video and keeps one colour; focus keeps its thick border and
/// `▸`; the active view tab is reverse and bold.
#[test]
fn styled_history_selection_low_colour() {
    use crate::theme::{Depth, Theme, Variant};
    let mut app = App::with_state(state_with(second_row_selected()), 100, 30);
    app.settle();
    insta::assert_snapshot!("history_selection_100x30_c16", app.styled_at(Depth::C16));
    let none = app.styled_with(Theme::builtin(Variant::Dark, Depth::None));
    assert!(!none.contains("Rgb") && !none.contains("Indexed"), "{none}");
    insta::assert_snapshot!("history_selection_100x30_no_color", none);
    // Light, truecolor: same structure, so the snapshot is the tokens'
    // job; here only that it draws and differs from dark.
    let light = app.styled_with(Theme::light());
    let dark = app.styled_with(Theme::dark());
    assert_ne!(light, dark);
}

/// CQ-5 (`docs/design/pending-rows.md`): a request on its way has a row
/// marked `wait` and a detail pane that says so; its end replaces the row
/// in place (same row, selection and row count untouched) and the detail is
/// read again.
#[test]
fn a_pending_row_is_marked_and_completed_in_place() {
    // Four rows, then a fifth that is pending and selected.
    let with_pending = || {
        let mut all = rows(4);
        let fake = Fake::default();
        let mut p = loaded(&all, &fake);
        let mut pending = row(5);
        pending.status = None;
        pending.outcome = HistoryOutcome::Pending;
        pending.response_len = None;
        pending.completed = None;
        pending.mime = None;
        pending.title = None;
        pending.timings = EntryTimings::default();
        assert_eq!(columns::status_text(&pending), "wait");
        all.push(pending.clone());
        p.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(pending),
                total: 5,
            },
            Some(&fake),
            Instant::now(),
        );
        serve(&mut p, &fake, &all);
        act(&mut p, &fake, Action::ScrollBottom);
        serve(&mut p, &fake, &all);
        assert_eq!(p.table.selected_id(), Some(HistoryId(5)));
        assert_eq!(
            p.table.selected_row().map(|r| r.outcome),
            Some(HistoryOutcome::Pending)
        );
        (all, fake, p)
    };
    let (_, _, p) = with_pending();
    let mut s = state_with(p);
    s.proxy.history = Some(5);
    let (screen, _) = draw(&mut s, 80, 24);
    // The lens list marks the pending row `···`; Enter opens its exchange.
    assert!(screen.contains("···"), "{screen}");
    s.apply(Action::Confirm);
    let (screen, _) = draw(&mut s, 80, 24);
    assert!(screen.contains("Waiting for the server"), "{screen}");
    assert!(
        screen.contains("Only the request was recorded so far"),
        "{screen}"
    );
    insta::assert_snapshot!("history_pending_row_80x24", screen);

    // The answer arrives: the same row, complete.
    let (mut all, fake, mut p) = with_pending();
    let done = row(5);
    all[4] = done.clone();
    let before = p.table.total();
    p.on_notice(
        &EngineNotice::HistoryUpdated {
            summary: Box::new(done),
        },
        Some(&fake),
        Instant::now(),
    );
    assert_eq!(
        p.table.selected_row().map(|r| (r.id, r.outcome, r.status)),
        Some((HistoryId(5), HistoryOutcome::Completed, Some(200))),
        "replaced in place"
    );
    assert_eq!(p.table.total(), before, "no second row");
    assert_eq!(p.table.selected_id(), Some(HistoryId(5)));
    // The exchange shown for it is read again.
    let calls = serve(&mut p, &fake, &all);
    assert!(
        calls
            .iter()
            .any(|c| matches!(c, Call::Load(_, id) if *id == HistoryId(5))),
        "the record is loaded again"
    );
    let mut s = state_with(p);
    s.proxy.history = Some(5);
    let (screen, _) = draw(&mut s, 80, 24);
    assert!(!screen.contains("···"), "{screen}");
    s.apply(Action::Confirm);
    let (screen, _) = draw(&mut s, 80, 24);
    assert!(!screen.contains("Waiting for the server"), "{screen}");
    assert!(screen.contains("HTTP/1.1 200 OK"), "{screen}");
}

/// CQ-5 (QA-CQ4-11): with a filter on, a pending row's end asks the list
/// again (the row may match only now, or no longer) and the selection
/// stays where it was; the lens list's three-cell status reads `···`.
#[test]
fn a_pending_rows_end_under_a_filter_asks_again_and_keeps_the_selection() {
    let (mut all, fake, mut p) = twenty();
    p.table.filter.text = "/".into();
    p.table.requery(Some(&fake));
    serve(&mut p, &fake, &all);
    assert!(p.table.filter.is_active());
    act(&mut p, &fake, Action::ScrollTop);
    act(&mut p, &fake, Action::ScrollDown);
    serve(&mut p, &fake, &all);
    let selected = p.table.selected_id();
    assert!(selected.is_some());
    // Row 9 ends (it was pending as far as this list knows).
    let mut done = row(9);
    done.status = Some(503);
    all[8] = done.clone();
    p.on_notice(
        &EngineNotice::HistoryUpdated {
            summary: Box::new(done),
        },
        Some(&fake),
        Instant::now(),
    );
    let calls = serve(&mut p, &fake, &all);
    assert!(
        calls.iter().any(|c| matches!(c, Call::Count(..))),
        "the filtered list is asked again"
    );
    assert_eq!(p.table.selected_id(), selected, "the selection stays");
    assert_eq!(p.table.total(), Some(20));

    let mut pending = row(5);
    pending.status = None;
    pending.outcome = HistoryOutcome::Pending;
    assert_eq!(super::lens_list::status_text(&pending), "···");
    assert_eq!(
        crate::ui::width(&super::lens_list::status_text(&pending)),
        3
    );
}

#[test]
fn new_rows_badge_snapshot() {
    let (mut all, fake, mut p) = twenty();
    act(&mut p, &fake, Action::ScrollDown);
    serve(&mut p, &fake, &all);
    for id in 21..=23 {
        all.push(row(id));
        p.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(row(id)),
                total: id as u64,
            },
            Some(&fake),
            Instant::now(),
        );
    }
    assert_eq!(p.table.unseen(), 3);
    let mut s = state_with(p);
    s.proxy.history = Some(23);
    let (screen, hits) = draw(&mut s, 80, 24);
    assert!(screen.contains(" 3 new ↓ "), "{screen}");
    let newest = HitTarget::Button(Box::new(Action::History(HistoryAction::Newest)));
    assert!(
        hits.regions().iter().any(|(_, t)| *t == newest),
        "badge is a button"
    );
    insta::assert_snapshot!("history_new_badge_80x24", screen);
}

fn filtered_to_nothing(all: &[HistorySummary], fake: &Fake) -> Proxy {
    let mut p = loaded(all, fake);
    act(&mut p, fake, Action::Search);
    for c in "nothing-matches".chars() {
        act(&mut p, fake, key(c));
    }
    act(
        &mut p,
        fake,
        Action::Key(KeyChord::new(Mods::NONE, Key::Enter)),
    );
    p
}

#[test]
fn a_pending_count_shows_loading() {
    let (all, fake, _) = twenty();
    let p = filtered_to_nothing(&all, &fake);
    let mut s = state_with(p);
    let (screen, _) = draw(&mut s, 80, 24);
    assert!(screen.contains("Loading history…"), "{screen}");
}

#[test]
fn a_filter_matching_nothing_says_so() {
    let (all, fake, _) = twenty();
    let mut p = filtered_to_nothing(&all, &fake);
    serve(&mut p, &fake, &all);
    let mut s = state_with(p);
    let (screen, _) = draw(&mut s, 80, 24);
    assert!(screen.contains("No matching items"), "{screen}");
    assert!(screen.contains("20 items hidden by the filter"), "{screen}");
}

#[test]
fn traffic_cannot_inject_terminal_escapes() {
    let mut evil = row(1);
    evil.url = "/\x1b]52;c;cHduZWQ=\x07\x1b[2J".into();
    evil.title = Some("\u{9b}31mred".into());
    let all = vec![evil];
    let fake = Fake::default();
    let p = loaded(&all, &fake);
    let mut s = state_with(p);
    let (screen, _) = draw(&mut s, 120, 40);
    assert!(!screen.contains('\x1b') && !screen.contains('\u{9b}') && !screen.contains('\x07'));
    assert!(screen.contains("/·]52;c;"), "{screen}");
}

/// Answers the record load in flight with `rec` instead of the fixture.
fn answer_load(p: &mut Proxy, fake: &Fake, rec: HistoryRecord) {
    let load = fake.take().into_iter().find_map(|c| match c {
        Call::Load(id, _) => Some(id),
        _ => None,
    });
    let Some(request) = load else {
        panic!("a record load is in flight");
    };
    p.on_notice(
        &EngineNotice::HistoryRecord {
            request,
            result: Ok(Some(Box::new(rec))),
        },
        Some(fake),
        Instant::now(),
    );
}

/// UX B7 #14: the stacked layouts (72x24, 60x16) with a selection.
#[test]
fn stacked_snapshots() {
    let (all, fake, mut p) = twenty();
    act(&mut p, &fake, Action::ScrollTop);
    act(&mut p, &fake, Action::ScrollDown);
    serve(&mut p, &fake, &all);
    let mut s = state_with(p);
    for (w, h) in [(72, 24), (60, 16)] {
        let (screen, _) = draw(&mut s, w, h);
        insta::assert_snapshot!(format!("history_stacked_{w}x{h}"), screen);
    }
}

/// UX B7 #8 and #14: sorted by Status descending, no header is cut.
#[test]
fn sorted_by_status_descending_snapshot() {
    let (all, fake, mut p) = twenty();
    for _ in 0..2 {
        act(
            &mut p,
            &fake,
            Action::History(HistoryAction::SortBy(HistoryColumn::Status)),
        );
    }
    serve(&mut p, &fake, &all);
    let mut s = state_with(p);
    let (screen, _) = draw(&mut s, 80, 24);
    assert!(screen.contains("Status▼"), "{screen}");
    assert!(screen.contains("Method│"), "{screen}");
    insta::assert_snapshot!("history_sorted_status_desc_80x24", screen);
}

/// UX B7 #6 and #14: the no-match state names both keys.
#[test]
fn no_match_snapshot() {
    let (all, fake, _) = twenty();
    let mut p = filtered_to_nothing(&all, &fake);
    serve(&mut p, &fake, &all);
    let mut s = state_with(p);
    let (screen, _) = draw(&mut s, 80, 24);
    assert!(screen.contains("/ edit · x clear filters"), "{screen}");
    insta::assert_snapshot!("history_no_match_80x24", screen);
}

/// UX B7 #9, #10 and #14, QA-15: a message over the view limit keeps its
/// true size in the title (B, KiB, MiB) and says it is cut in the border.
#[test]
fn truncated_message_snapshot() {
    let (all, fake, mut p) = twenty();
    act(&mut p, &fake, Action::ScrollTop);
    let mut rec = record(&all[0]);
    let n = 5 * 1024 * 1024;
    let mut big =
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {n}\r\n\r\n")
            .into_bytes();
    big.resize(big.len() + n, b'a');
    rec.response = Some(HttpMessage::response(big));
    answer_load(&mut p, &fake, rec);
    let mut s = state_with(p);
    // QA-2751: the cut note outlasts the rule's meta (whole at 200).
    let (wide, _) = draw(&mut s, 200, 40);
    let rule = wide
        .lines()
        .find(|l| l.contains("─ Response"))
        .unwrap_or_default();
    assert!(rule.contains("· Showing first 256 KiB"), "{wide}");
    // Without the page the column's rule has 61 cells (beside the page a
    // rule of 48 has the caveat mark alone, as at 80 columns).
    s.apply(Action::History(HistoryAction::Places));
    s.rail.hidden = true;
    let (screen, _) = draw(&mut s, 121, 40);
    assert!(!screen.contains("K B"), "{screen}");
    assert!(screen.contains("Showing first 256 KiB"), "{screen}");
    insta::assert_snapshot!("history_truncated_120x40", screen);
}

/// UX B7 #11 and #14: the selected row's comment in the border while the
/// Comment column is hidden.
#[test]
fn comment_in_border_snapshot() {
    let (all, fake, mut p) = twenty();
    act(&mut p, &fake, Action::ScrollTop);
    for _ in 0..3 {
        act(&mut p, &fake, Action::ScrollDown);
    }
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_id(), Some(HistoryId(4)));
    let mut s = state_with(p);
    // One column at 80 cells: the comment is on the opened exchange's
    // header line (QA-1623, U5).
    let _ = draw(&mut s, 80, 24);
    s.apply(Action::Confirm);
    let (screen, _) = draw(&mut s, 80, 24);
    assert!(screen.contains("check this"), "{screen}");
    insta::assert_snapshot!("history_comment_border_80x24", screen);
    // With the column shown (wide), the border stays plain.
    let (screen, _) = draw(&mut s, 200, 60);
    assert!(!screen.contains("━ * check this ━"), "{screen}");
}

/// UX B7 #1 and #14: following, the selection stays put and the badge
/// counts once the next row would have hidden it.
#[test]
fn badge_with_a_kept_selection_snapshot() {
    let (mut all, fake, mut p) = twenty();
    p.table.set_view_rows(8, Some(&fake));
    act(&mut p, &fake, Action::ScrollBottom);
    for _ in 0..5 {
        act(&mut p, &fake, Action::ScrollUp);
    }
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_id(), Some(HistoryId(15)));
    for id in 21..=24 {
        all.push(row(id));
        p.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(row(id)),
                total: id as u64,
            },
            Some(&fake),
            Instant::now(),
        );
        serve(&mut p, &fake, &all);
    }
    assert_eq!(p.table.selected_id(), Some(HistoryId(15)));
    assert_eq!(p.table.unseen(), 2);
    let mut s = state_with(p);
    s.proxy.history = Some(24);
    let (screen, _) = draw(&mut s, 80, 24);
    assert!(screen.contains(" 2 new ↓ "), "{screen}");
    assert!(screen.contains("▸  15"), "{screen}");
    insta::assert_snapshot!("history_badge_kept_selection_80x24", screen);
}

#[path = "qa_tests.rs"]
mod qa_tests;

// ---- context menus (E3) -----------------------------------------------------

fn disabled(m: &crate::menu::Menu, a: &Action) -> Option<&'static str> {
    m.item(a).and_then(|i| i.disabled)
}

#[test]
fn the_row_menu_needs_a_row_and_highlights_with_a_check() {
    use crate::menu::MenuTarget;
    let (all, fake, mut p) = twenty();
    let m = p
        .context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("row menu"));
    crate::menu::tests::assert_in_palette(&m);
    for a in [
        Action::SendToRecast,
        Action::SendToRitual,
        Action::CopyUrl,
        Action::CopyAsCurl,
        Action::CopyAsHttp,
        Action::History(HistoryAction::Comment),
        Action::History(HistoryAction::Delete),
    ] {
        assert_eq!(disabled(&m, &a), Some("no item selected"), "{a:?}");
    }
    act(&mut p, &fake, Action::ScrollTop);
    serve(&mut p, &fake, &all);
    fake.take();
    let m = p
        .context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("row menu"));
    assert_eq!(disabled(&m, &Action::SendToRecast), None);
    // The Highlight submenu has the nine colours and None, the row's
    // current one checked; picking one goes to the engine.
    let none = Action::History(HistoryAction::SetHighlight(None));
    assert_eq!(m.item(&none).and_then(|i| i.checked), Some(true));
    let blue = Action::History(HistoryAction::SetHighlight(Some(Highlight::Blue)));
    act(&mut p, &fake, blue.clone());
    let id = p.table.selected_id().unwrap_or(HistoryId(0));
    assert_eq!(fake.take(), [Call::Highlight(id, Some(Highlight::Blue))]);
    let m = p
        .context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("row menu"));
    assert_eq!(m.item(&blue).and_then(|i| i.checked), Some(true));
    assert_eq!(m.item(&none).and_then(|i| i.checked), Some(false));
    // + 1: Send to Transmuter (QA-130); + 1: Columns and sort… (UX-01-02);
    // + 1: the peek (UX-03-02, every width); + 1: Save request (P-DE-9).
    assert_eq!(m.actions().len(), 5 + 2 + 10 + 2 + 1 + 1 + 1 + 1);
}

/// H3: Send to Scry from a history row takes the loaded record's
/// request or response; the row menu offers both once it has loaded.
#[test]
fn send_to_scry_takes_the_rows_request_or_response() {
    use crate::menu::MenuTarget;
    use crate::tools::{ComparePart, ToolView};
    let all = rows(10);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    assert_eq!(p.compare_source(ComparePart::Request), None, "no row");
    act(&mut p, &fake, Action::ScrollTop);
    assert_eq!(p.compare_source(ComparePart::Request), None, "loading");
    let m = p
        .context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("row menu"));
    assert_eq!(disabled(&m, &Action::SendResponseToScry), Some("loading"));
    serve(&mut p, &fake, &all);
    let req = p
        .compare_source(ComparePart::Request)
        .unwrap_or_else(|| panic!("request"));
    assert!(req
        .bytes
        .as_bytes()
        .ends_with(b"Cookie: session=abc123\r\n\r\n"));
    assert!(
        req.label.starts_with("Proxy #") && req.label.ends_with(" · request"),
        "{}",
        req.label
    );
    let resp = p
        .compare_source(ComparePart::Response)
        .unwrap_or_else(|| panic!("response"));
    assert!(resp.bytes.as_bytes().starts_with(b"HTTP/1.1 200 OK"));
    let m = p
        .context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("row menu"));
    assert_eq!(disabled(&m, &Action::SendToScry), None);
    assert_eq!(disabled(&m, &Action::SendResponseToScry), None);
    // In a message pane the editor is the source, with its row (UA2).
    p.panes.set_focus(REQUEST);
    let from_pane = p.compare_source(ComparePart::Request);
    assert!(
        from_pane.is_some_and(|s| s.origin.is_some() && s.label.ends_with(" › Request")),
        "the pane's message keeps its row"
    );
    assert_eq!(p.compare_source(ComparePart::Response), None);
}

#[test]
fn the_header_menu_sorts_and_toggles_columns() {
    use crate::menu::MenuTarget;
    let (_, fake, mut p) = twenty();
    let header = |c: HistoryColumn| {
        MenuTarget::Pointer(MouseAt {
            column: 3,
            row: 3,
            target: Some(HitTarget::Button(Box::new(Action::History(
                HistoryAction::SortBy(c),
            )))),
            mods: Mods::NONE,
        })
    };
    let m = p
        .context_menu(&header(HistoryColumn::Host))
        .unwrap_or_else(|| panic!("header menu"));
    crate::menu::tests::assert_in_palette(&m);
    let by_host = Action::History(HistoryAction::SortBy(HistoryColumn::Host));
    assert_eq!(disabled(&m, &by_host), None);
    // The lens list's optional columns toggle (Length is a core column).
    let length = Action::History(HistoryAction::ToggleColumn(HistoryColumn::Mime));
    assert_eq!(m.item(&length).and_then(|i| i.checked), Some(true));
    assert_eq!(m.item(&length).map(|i| i.label.as_str()), Some("Type"));
    // TLS cannot be sorted: disabled with a reason.
    let m = p
        .context_menu(&header(HistoryColumn::Tls))
        .unwrap_or_else(|| panic!("header menu"));
    assert_eq!(
        disabled(
            &m,
            &Action::History(HistoryAction::SortBy(HistoryColumn::Tls))
        ),
        Some("not sortable")
    );
    act(&mut p, &fake, length.clone());
    let m = p
        .context_menu(&header(HistoryColumn::Host))
        .unwrap_or_else(|| panic!("header menu"));
    assert_eq!(m.item(&length).and_then(|i| i.checked), Some(false));
    // Filter chips, the filter bar and the badge have no menu.
    let bar = MenuTarget::Pointer(MouseAt {
        column: 3,
        row: 3,
        target: Some(HitTarget::Button(Box::new(Action::Search))),
        mods: Mods::NONE,
    });
    assert!(p.context_menu(&bar).is_none());
}

/// QA-33: a right press in the read-only Request or Response pane opens
/// the same editor menu as `Alt+M` there, not the history row menu, also
/// while another menu is open (the press used to hit that menu's backdrop
/// and reopen it for the old focus, the history table).
#[test]
fn right_click_in_a_message_pane_opens_its_editor_menu() {
    for pane in [REQUEST, RESPONSE] {
        let mut app = App::with_state(state_with(second_row_selected()), 120, 40);
        app.settle();
        let is_pane = |t: &HitTarget| matches!(t, HitTarget::Pane { pane: p, .. } if *p == pane);
        let (x, top) = app.find(is_pane);
        // The pane's second-to-last row: below where the row menu opens.
        let mut bottom = top;
        while app.hits().hit(x + 3, bottom + 1).is_some_and(is_pane) {
            bottom += 1;
        }
        let (x, y) = (x + 3, bottom - 1);
        app.right_click(x, y);
        let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
            panic!("no menu");
        };
        let by_pointer = m.actions();
        // The tester's case: a menu is already open (the row menu) and the
        // right press lands on the pane beside it. The press reopens the
        // menu for what lies under the pointer, not for the old focus.
        app.keys("esc");
        // The selected row (the one whose record the panes show).
        let (rx, ry) = app.find(|t| {
            matches!(
                t,
                HitTarget::Row {
                    pane: HISTORY,
                    row: 1,
                    ..
                }
            )
        });
        app.right_click(rx + 2, ry);
        assert!(
            matches!(&app.state.overlay, Some(crate::app::Overlay::Menu(m)) if m.item(&Action::History(HistoryAction::Delete)).is_some()),
            "the row menu"
        );
        assert_eq!(
            app.hits().hit(x, y),
            Some(&HitTarget::Backdrop),
            "beside the menu"
        );
        assert!(
            app.hits().hit_beneath_backdrop(x, y).is_some_and(is_pane),
            "{:?}",
            app.hits().hit_beneath_backdrop(x, y)
        );
        app.right_click(x, y);
        let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
            panic!("no menu after reopening");
        };
        assert_eq!(m.actions(), by_pointer, "{pane}: reopened on the pane");
        assert_eq!(app.state.tools[ToolId::Proxy.index()].panes().focus(), pane);
        assert!(
            m.item(&Action::SelectAll).is_some(),
            "{pane}: {by_pointer:?}"
        );
        assert!(m.item(&Action::ExpandSelection).is_some(), "{pane}");
        assert!(
            m.item(&Action::History(HistoryAction::Delete)).is_none(),
            "{pane}: not the row menu"
        );
        let proxy = &app.state.tools[ToolId::Proxy.index()];
        assert_eq!(proxy.panes().focus(), pane);
        // The keyboard menu of the same pane has the same rows.
        app.keys("esc alt+m");
        let Some(crate::app::Overlay::Menu(k)) = &app.state.overlay else {
            panic!("no keyboard menu");
        };
        assert_eq!(k.actions(), by_pointer, "{pane}");
    }
}

/// QA-33 with the real engine (history rows and records come through the
/// history API, as in the app the tester ran).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn right_click_in_a_message_pane_opens_its_editor_menu_with_the_real_engine() {
    use crate::testkit::{echo_origin, roundtrip, RealEngine};
    let mut rig = RealEngine::start().await;
    let origin = echo_origin().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    let proxy = rig.proxy_addr().await;
    let req = format!(
        "GET http://{origin}/qa33-probe HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n"
    );
    roundtrip(proxy, req.as_bytes()).await;
    app.wait_for_screen(&mut rig, "/qa33-probe").await;
    let (x, y) = app.find(|t| matches!(t, HitTarget::Row { pane: HISTORY, .. }));
    app.click(x + 2, y);
    app.wait_for_screen(&mut rig, "Connection: close").await;
    for pane in [REQUEST, RESPONSE] {
        let (x, y) = app.find(|t| matches!(t, HitTarget::Pane { pane: p, .. } if *p == pane));
        app.right_click(x + 3, y + 2);
        let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
            panic!("no menu");
        };
        assert!(
            m.item(&Action::SelectAll).is_some(),
            "{pane}: {:?}",
            m.actions()
        );
        assert!(
            m.item(&Action::History(HistoryAction::Delete)).is_none(),
            "{pane}: not the row menu"
        );
        app.keys("esc");
    }
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-90: a right press on an unselected row opens its menu before the
/// row's record has loaded; when the record lands the open menu is
/// rebuilt, so Send to Scry (request / response) become enabled and
/// run without reopening the menu.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_row_menu_opened_while_loading_enables_its_items_when_the_record_lands() {
    use crate::testkit::{echo_origin, roundtrip, RealEngine};
    let mut rig = RealEngine::start().await;
    let origin = echo_origin().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    let proxy = rig.proxy_addr().await;
    for path in ["/qa90-one", "/qa90-two"] {
        let req = format!(
            "GET http://{origin}{path} HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n"
        );
        roundtrip(proxy, req.as_bytes()).await;
        app.wait_for_screen(&mut rig, path).await;
    }
    let row = |r: usize| move |t: &HitTarget| matches!(t, HitTarget::Row { pane: HISTORY, row, .. } if *row == r as u64);
    let (x, y) = app.find(row(0));
    app.click(x + 2, y);
    // This row's record is the loaded one, so the other row's is not.
    for _ in 0..crate::testkit::engine::polls(25) {
        let tool = app.state.tools.get(ToolId::Proxy.index());
        if tool.is_some_and(|t| {
            crate::tools::sources_of(t.as_ref())
                .compare_source(crate::tools::ComparePart::Request)
                .is_some()
        }) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    let (x, y) = app.find(row(1));
    app.right_click(x + 2, y);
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
    // QA-130: the rebuild keeps the app's Findings rows (and Transmuter).
    for a in [
        Action::SendToScry,
        Action::SendResponseToScry,
        Action::SendToTransmuter,
        Action::Findings(crate::tools::findings::actions::FindingsCmd::CreateFrom),
        Action::Findings(crate::tools::findings::actions::FindingsCmd::AddEvidence),
    ] {
        assert_eq!(state(&app, &a), Some(None), "{a:?} after the record");
    }
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("the menu stays open");
    };
    let at = m
        .entries()
        .iter()
        .position(|e| matches!(e, crate::menu::Entry::Item(i) if i.action == Action::SendToScry))
        .unwrap_or_else(|| panic!("row"));
    app.act(Action::ActivateMenuRow { level: 0, row: at });
    assert!(app.state.overlay.is_none());
    assert!(
        app.toast().starts_with("Sent to Scry #1"),
        "{}",
        app.toast()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

#[test]
fn the_message_panes_have_the_read_only_editor_menu() {
    use crate::menu::{MenuTarget, NO_SELECTION, READ_ONLY};
    let mut p = second_row_selected();
    for pane in [REQUEST, RESPONSE] {
        p.panes.set_focus(pane);
        let m = p
            .context_menu(&MenuTarget::Keyboard)
            .unwrap_or_else(|| panic!("editor menu"));
        crate::menu::tests::assert_in_palette(&m);
        assert_eq!(disabled(&m, &Action::Cut), Some(READ_ONLY));
        assert_eq!(disabled(&m, &Action::PasteClipboard), Some(READ_ONLY));
        assert_eq!(disabled(&m, &Action::Copy), Some(NO_SELECTION));
        assert_eq!(disabled(&m, &Action::SelectAll), None);
        assert_eq!(disabled(&m, &Action::SendToRecast), None);
        assert_eq!(
            m.item(&Action::ToggleWrap).and_then(|i| i.checked),
            Some(true)
        );
        assert!(m.item(&Action::History(HistoryAction::Delete)).is_none());
    }
}

#[test]
fn right_click_on_a_row_selects_it_and_opens_the_row_menu() {
    let (_, _, p) = twenty();
    let mut app = App::with_state(state_with(p), 120, 40);
    app.settle();
    let (x, y) = app.find(|t| {
        matches!(
            t,
            HitTarget::Row {
                pane: HISTORY,
                row: 10,
                ..
            }
        )
    });
    app.right_click(x + 2, y);
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu");
    };
    assert_eq!(m.anchor, Some(ratatui::layout::Position::new(x + 2, y)));
    let proxy = &app.state.tools[ToolId::Proxy.index()];
    assert_eq!(proxy.panes().focus(), HISTORY);
    insta::assert_snapshot!("history_row_menu_120x40", app.screen());
}

/// QA-16: right-clicking a history row that is not selected selects it and
/// opens its context menu with the row actions that used to be palette-only
/// (Copy URL / Copy as curl, Comment, Delete). The Highlight submenu is there
/// too. Resolved by the proxy row-menu work (QA-90, QA-33); this pins the
/// end-to-end right-click path for the exact actions QA-16 named.
#[test]
fn qa16_right_click_unselected_row_menu_has_the_row_actions() {
    let (_, _, p) = twenty();
    let mut app = App::with_state(state_with(p), 120, 40);
    app.settle();
    // Select the first row, then right-click a different, unselected one.
    app.act(Action::ScrollTop);
    let (x, y) = app.find(|t| {
        matches!(
            t,
            HitTarget::Row {
                pane: HISTORY,
                row: 7,
                ..
            }
        )
    });
    app.right_click(x + 2, y);
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu: {:?}", app.state.overlay);
    };
    let actions = m.actions();
    for a in [
        Action::CopyUrl,
        Action::CopyAsCurl,
        Action::History(HistoryAction::Comment),
        Action::History(HistoryAction::Delete),
    ] {
        assert!(actions.contains(&a), "menu missing {a:?}: {actions:?}");
    }
    assert!(app.screen().contains("Highlight"), "{}", app.screen());
}

/// QA-1721: the Delete dialog over marked rows keeps the marks until it is
/// answered (Cancel: all still marked; confirm: used and gone). QA-1726: a
/// filter change keeps marks on rows it hides, and the dialog says how many
/// of the marked rows the filter hides; the delete takes every marked row.
#[test]
fn marked_delete_waits_for_the_answer_and_names_hidden_marks() {
    use crate::tools::{MarkCmd, Marks};
    let (all, fake, mut p) = twenty();
    act(&mut p, &fake, Action::ScrollTop);
    serve(&mut p, &fake, &all);
    // #1 (/login…) and #2 (/api/v1/users/42).
    let _ = p.mark(MarkCmd::Toggle);
    act(&mut p, &fake, Action::ScrollDown);
    let _ = p.mark(MarkCmd::Toggle);
    assert_eq!(p.marked_count(), 2);
    let title = |reqs: &[AppRequest]| match reqs {
        [AppRequest::Confirm(d)] => (d.id, d.title.clone()),
        other => panic!("{other:?}"),
    };
    let reqs = act(&mut p, &fake, Action::History(HistoryAction::Delete));
    let (id, t) = title(&reqs);
    assert_eq!(t, "Delete 2 requests?");
    assert_eq!(p.marked_count(), 2, "the dialog keeps the marks");
    let mut cx = ToolCx::default();
    p.on_dialog(id, false, &mut cx);
    assert_eq!(p.marked_count(), 2, "Cancel keeps them");
    // A filter that hides #1: the whole matched set (#2, #7, #12, #17) is
    // held, so the count is exact.
    let t0 = Instant::now();
    p.table.set_text("users", t0);
    p.table.on_tick(t0 + table::FILTER_DEBOUNCE, Some(&fake));
    serve(&mut p, &fake, &all);
    assert!(p.table.holds_whole_set());
    let reqs = act(&mut p, &fake, Action::History(HistoryAction::Delete));
    let (id, t) = title(&reqs);
    assert_eq!(t, "Delete 2 requests? · 1 is hidden by the filter");
    p.on_dialog(id, true, &mut cx);
    assert_eq!(p.marked_count(), 0, "a confirm used the marks");
}

#[path = "lens_tests.rs"]
mod lens_u3;

#[path = "peek_tests.rs"]
mod peek_u4;

#[path = "levels_tests.rs"]
mod levels_u5;

#[path = "hide_tests.rs"]
mod hide_b8;

#[path = "decoded_tests.rs"]
mod decoded_e6;

#[path = "layout_tests.rs"]
mod layout_e3;

#[path = "rewrite_tests.rs"]
mod rewrite_mr;

#[path = "page_tests.rs"]
mod page_19;

#[path = "tree_tests.rs"]
mod tree_st5;

/// U6 review: `go to id…` beyond the loaded window loads the row and the
/// store's count places it; a row the filter hides brings the old
/// selection back and says so once; a missing row says so.
#[test]
fn go_to_id_beyond_the_window_and_hidden_by_the_filter() {
    use crate::tools::GoTo;
    let all = rows(10_000);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    assert!(!p.table.holds(HistoryId(5)));
    assert_eq!(
        p.seek.start(&mut p.table, HistoryId(5), Some(&fake)),
        GoTo::Pending
    );
    let calls = serve(&mut p, &fake, &all);
    // QA-1803: the row's summary is read (a one-row query), not the whole
    // record with both bodies (the one load is the selected row's preview,
    // asked once the count has placed it).
    assert!(
        matches!(calls.first(), Some(Call::Query(_, q, _)) if q.limit == 1),
        "{calls:?}"
    );
    let count = calls.iter().position(|c| matches!(c, Call::Count(..)));
    let load = calls.iter().position(|c| matches!(c, Call::Load(..)));
    assert!(load.is_none() || load > count, "{calls:?}");
    assert_eq!(p.table.selected_row().map(|r| r.id), Some(HistoryId(5)));
    assert_eq!(p.seek.take_note(&mut p.table), None);

    // Filtered to `/static/app.js` (ids ≡ 3 mod 5): 2000 rows, more than
    // the window holds.
    p.table.filter.text = "static".into();
    p.table.requery(Some(&fake));
    serve(&mut p, &fake, &all);
    act(&mut p, &fake, Action::ScrollTop);
    serve(&mut p, &fake, &all);
    let before = p.table.selected_row().map(|r| r.id);
    assert!(before.is_some_and(|id| id.0 % 5 == 3), "{before:?}");
    assert!(!p.table.holds_whole_set());
    assert_eq!(
        p.seek.start(&mut p.table, HistoryId(4), Some(&fake)),
        GoTo::Pending
    );
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_row().map(|r| r.id), before);
    assert_eq!(
        p.seek.take_note(&mut p.table).as_deref(),
        Some("#4 is not in the current filter")
    );
    assert_eq!(p.seek.take_note(&mut p.table), None, "said once");

    // In the filter but outside the window: loaded and selected.
    assert!(!p.table.holds(HistoryId(9_998)));
    p.seek.start(&mut p.table, HistoryId(9_998), Some(&fake));
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_row().map(|r| r.id), Some(HistoryId(9_998)));
    assert_eq!(p.seek.take_note(&mut p.table), None);

    // No such row.
    p.seek.start(&mut p.table, HistoryId(20_000), Some(&fake));
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_row().map(|r| r.id), Some(HistoryId(9_998)));
    assert_eq!(
        p.seek.take_note(&mut p.table).as_deref(),
        Some("No request #20000")
    );
}

/// QA-1804: a selection move while `go to id…` is still loading cancels it
/// (the late answer, at either stage, must not move the selection back).
#[test]
fn a_move_cancels_a_go_to_id_still_loading() {
    use crate::tools::GoTo;
    let all = rows(10_000);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    let at = p.table.selected_row().map(|r| r.id);
    // Stage one: the summary read is in flight.
    assert_eq!(
        p.seek.start(&mut p.table, HistoryId(5), Some(&fake)),
        GoTo::Pending
    );
    act(&mut p, &fake, Action::ScrollUp);
    let moved = p.table.selected_row().map(|r| r.id);
    assert_ne!(moved, at, "the move happened");
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_row().map(|r| r.id), moved);
    assert_eq!(p.seek.take_note(&mut p.table), None);

    // Stage two: the summary is in, the count that places it is not.
    p.seek.start(&mut p.table, HistoryId(7), Some(&fake));
    let calls = fake.take();
    for c in &calls {
        if let Call::Query(id, q, at) = c {
            let notice = EngineNotice::HistoryPage {
                request: *id,
                result: Ok(page_of(&all, q)),
                tally: Some(tally(&all, q, at.as_ref(), Some(10_000))),
            };
            p.on_notice(&notice, Some(&fake), Instant::now());
        }
    }
    act(&mut p, &fake, Action::ScrollUp);
    let moved = p.table.selected_row().map(|r| r.id);
    serve(&mut p, &fake, &all);
    assert_ne!(moved, Some(HistoryId(7)));
    assert_eq!(p.table.selected_row().map(|r| r.id), moved);
    assert_eq!(p.seek.take_note(&mut p.table), None);
}

/// QA-1801: beside the list (U5) the exchange column keeps the last record
/// only while a row is selected; a filter that empties the list must not
/// leave the previous row's request and response (and its `#id` header)
/// on screen as if it were still in the list.
#[test]
fn the_exchange_column_clears_when_the_filter_empties_the_list() {
    let all = rows(30);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    act(&mut p, &fake, Action::ScrollTop);
    serve(&mut p, &fake, &all);
    p.traffic.preview = Some(Rect::new(60, 1, 60, 30));
    let sel = p.table.selected_id();
    assert!(sel.is_some());
    assert_eq!(p.shown_record().map(|l| l.record.summary.id), sel);

    // The next row was deleted before its record loaded: the old picture
    // goes, the header names the selected row only.
    act(&mut p, &fake, Action::ScrollDown);
    let next = p.table.selected_id();
    assert_ne!(next, sel);
    let load = fake.take().into_iter().find_map(|c| match c {
        Call::Load(rid, hid) if Some(hid) == next => Some(rid),
        _ => None,
    });
    let Some(rid) = load else {
        panic!("no load for {next:?}")
    };
    p.on_notice(
        &EngineNotice::HistoryRecord {
            request: rid,
            result: Ok(None),
        },
        Some(&fake),
        Instant::now(),
    );
    assert!(
        p.shown_record().is_none(),
        "a deleted row shows no other row"
    );
    let now = std::time::SystemTime::now();
    let line = crate::tools::LensData::exchange_line(&p, now);
    assert_eq!(
        line.map(|l| l.id),
        next.map(|id| format!("#{}", id.0)),
        "the header names the selected row"
    );

    p.table.filter.text = "no-such-path-anywhere".into();
    p.table.requery(Some(&fake));
    serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_id(), None, "the list is empty");
    assert!(
        p.shown_record().is_none(),
        "the exchange column still shows {:?}",
        p.shown_record().map(|l| l.record.summary.id)
    );
    let now = std::time::SystemTime::now();
    assert_eq!(crate::tools::LensData::exchange_line(&p, now), None);
}

/// Scry on Traffic (P0.6 merge): the HTTP history detail offers its loaded
/// exchange, keyed by row, so A can be a history row and B a Recast attempt.
#[test]
fn traffic_offers_the_loaded_exchange_to_scry() {
    let p = second_row_selected();
    let id = p.loaded.as_ref().map(|l| l.record.summary.id.0);
    let item = p.scry_source();
    assert_eq!(
        item.as_ref().and_then(|i| i.key.clone()),
        id.map(|id| format!("history:{id}"))
    );
    assert!(item
        .as_ref()
        .is_some_and(|i| i.label.starts_with("Traffic #") && i.response.is_some()));
}

/// UA2 (SCRY-02): Send to Scry from a Traffic message pane keeps
/// the row it came from (and the whole stored message, never the view cut).
#[test]
fn send_to_scry_from_a_message_pane_keeps_its_row() {
    let all = rows(3);
    let fake = Fake::default();
    let mut p = loaded(&all, &fake);
    serve(&mut p, &fake, &all);
    act(&mut p, &fake, Action::ScrollTop);
    serve(&mut p, &fake, &all);
    let id = p.table.selected_id().unwrap_or_else(|| panic!("selected"));
    p.panes.set_focus(RESPONSE);
    let src = crate::tools::Sources::compare_source(&p, crate::tools::ComparePart::Request)
        .unwrap_or_else(|| panic!("a source"));
    assert_eq!(src.label, format!("Proxy {id} › Response"));
    assert_eq!(src.origin.map(|o| o.id), Some(id));
    p.panes.set_focus(REQUEST);
    let src = crate::tools::Sources::compare_source(&p, crate::tools::ComparePart::Request)
        .unwrap_or_else(|| panic!("a source"));
    assert_eq!(src.label, format!("Proxy {id} › Request"));
    let whole = p.selected_record().map(|l| l.record.request.clone());
    assert_eq!(Some(src.bytes), whole, "the stored request");
}

/// EG5 (spec P3, acceptance 11): the `derived ·` line above the request
/// reads the world: the param's two clauses (`id seen N times here · same
/// name on M other endpoints`) in the old clause's place, escaped, cut from
/// the right to the pane.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_derived_line_reads_the_param_of_this_endpoint_from_the_world() {
    use crate::engine::graph::EntityReply;
    use crate::testkit::RealEngine;
    use hexe_core::history::NewEntry;
    use hexe_core::net::Target;
    let row = |path: &str| {
        NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "shop.example", 443),
            HttpMessage::request(
                format!("GET {path} HTTP/1.1\r\nHost: shop.example\r\n\r\n").into_bytes(),
            ),
            Some(HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec())),
        )
    };
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let ids = handle
        .history()
        .unwrap()
        .insert(vec![
            row("/user?id=1"),
            row("/user?id=2"),
            row("/other?id=3"),
        ])
        .await
        .unwrap();
    // Before the UI looks: the world holds the param (it takes the rows in
    // its own time).
    let mut ready = false;
    for _ in 0..crate::testkit::engine::polls(50) {
        let req = handle.graph().entity_enrich(ids[0].id);
        let n = rig
            .wait_for(
                "enrichment",
                |n| matches!(n, EngineNotice::Entity { request, .. } if *request == req),
            )
            .await;
        if let EngineNotice::Entity {
            result:
                Ok(EntityReply::Enrich {
                    enrichment: Some(e),
                    ..
                }),
            ..
        } = n
        {
            if e.lines.iter().any(|l| l.text.contains("seen 2 times here")) {
                ready = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "the world never held the param");
    let mut app = App::sized(160, 40);
    app.no_panel();
    app.attach(&rig);
    app.wait_for_screen(&mut rig, "/other?id=3").await;
    // A `/user` row (the oldest; the list is newest first, so the last
    // one listed).
    let rows: Vec<(u16, u16)> = app
        .hits()
        .regions()
        .iter()
        .filter_map(|(r, t)| match t {
            HitTarget::Row { pane: HISTORY, .. } => Some((r.x, r.y)),
            _ => None,
        })
        .collect();
    let (x, y) = *rows.last().expect("history rows");
    app.click(x + 2, y);
    app.wait_for_screen(&mut rig, "GET /user?id=1 HTTP/1.1")
        .await;
    // §19: one word on the rule until it is asked for.
    app.wait_for_screen(&mut rig, "1 derived").await;
    assert!(!app.screen().contains("derived · id"), "{}", app.screen());
    let (x, y) = app.find_text("1 derived");
    app.click(x + 3, y);
    app.wait_for_screen(
        &mut rig,
        "derived · id seen 2 times here · same name on 1 other endpoint",
    )
    .await;
    rig.shutdown(Duration::from_secs(3)).await;
}

/// CQ-5 through the whole app (real engine, proxy, recorder, fan-out): a
/// request a server sits on has its `wait` row before the answer, and the
/// same row shows the answer afterwards. One row, never two.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_exchange_shows_a_pending_row_that_completes_with_the_real_engine() {
    use crate::testkit::RealEngine;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    // An origin that answers only when released.
    let gate = std::sync::Arc::new(tokio::sync::Notify::new());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = listener.local_addr().unwrap();
    let release = gate.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let gate = gate.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 512];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                gate.notified().await;
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });

    let mut rig = RealEngine::start().await;
    let mut app = App::sized(80, 24);
    app.attach(&rig);
    let proxy = rig.proxy_addr().await;
    let mut client = tokio::net::TcpStream::connect(proxy).await.unwrap();
    let req = format!(
        "GET http://{origin}/cq5-slow HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n"
    );
    client.write_all(req.as_bytes()).await.unwrap();
    app.wait_for_screen(&mut rig, "/cq5-slow").await;
    let screen = app.screen();
    assert!(screen.contains("···"), "the pending marker\n{screen}");
    assert_eq!(screen.matches("/cq5-slow").count(), 1, "{screen}");

    release.notify_one();
    app.wait_for_screen(&mut rig, " 200 ").await;
    let screen = app.screen();
    assert!(!screen.contains("···"), "completed in place\n{screen}");
    assert_eq!(screen.matches("/cq5-slow").count(), 1, "one row\n{screen}");
    let mut answer = Vec::new();
    let _ = client.read_to_end(&mut answer).await;
    assert!(answer.ends_with(b"ok"));
    rig.shutdown(Duration::from_secs(3)).await;
}
