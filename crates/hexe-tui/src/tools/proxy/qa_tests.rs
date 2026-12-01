//! QA tests for the history table (B7 review): a model test that drives the
//! table against a fake store with interleaved inserts, deletes, engine
//! answers delivered out of order and random navigation, and checks that
//! once everything has settled the window agrees with the store.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use hexe_core::history::{HistoryId, HistorySummary};
use proptest::prelude::*;

use super::super::actions::{FilterToggle, HistoryAction, HistoryColumn, StatusClass};
use super::super::table::{sort_column, CACHE_ROWS, LIVE_REFRESH};
use super::super::*;
use super::{matching, record, row, rows, Call, Fake};
use crate::tools::ToolCx;

/// One step of the model.
#[derive(Debug, Clone)]
enum Op {
    /// The proxy records `n` rows (store first, notice queued in the fan-out).
    Insert(u16),
    /// `n` rows starting at a pseudo-random position are deleted.
    Delete(u16, u16),
    /// The engine answers one outstanding request (picked by `k`; spawned
    /// tasks finish in any order).
    Answer(u16),
    /// The fan-out forwards one notice to the UI channel.
    Fanout,
    /// The UI handles the next message on its channel.
    Deliver,
    /// A user action.
    Nav(Nav),
    /// The timers fire.
    Tick,
    /// The terminal changes size.
    Resize(u16),
    /// Everything settles; invariants are checked.
    Settle,
}

#[derive(Debug, Clone, Copy)]
enum Nav {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    WheelUp,
    WheelDown,
    Newest,
    FilterClientError,
    ToggleDir,
    /// Sort by status (again: reverse); NULL keys come from failed rows.
    SortStatus,
    Click(u16),
}

fn nav() -> impl Strategy<Value = Nav> {
    prop_oneof![
        Just(Nav::Up),
        Just(Nav::Down),
        Just(Nav::PageUp),
        Just(Nav::PageDown),
        Just(Nav::Home),
        Just(Nav::End),
        Just(Nav::WheelUp),
        Just(Nav::WheelDown),
        Just(Nav::Newest),
        Just(Nav::FilterClientError),
        Just(Nav::ToggleDir),
        Just(Nav::SortStatus),
        (0u16..40).prop_map(Nav::Click),
    ]
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => (1u16..4).prop_map(Op::Insert),
        1 => (0u16..400).prop_map(|n| Op::Insert(n.max(1))),
        2 => (any::<u16>(), 1u16..30).prop_map(|(k, n)| Op::Delete(k, n)),
        6 => any::<u16>().prop_map(Op::Answer),
        4 => Just(Op::Fanout),
        6 => Just(Op::Deliver),
        5 => nav().prop_map(Op::Nav),
        1 => Just(Op::Tick),
        1 => (3u16..60).prop_map(Op::Resize),
        1 => Just(Op::Settle),
    ]
}

/// A row of the model: every seventh request failed (no status, so the
/// status sort has NULL keys).
fn model_row(id: i64) -> HistorySummary {
    let mut r = row(id);
    if id % 7 == 0 {
        r.status = None;
        r.response_len = None;
        r.outcome = hexe_core::history::HistoryOutcome::Failed;
        r.error = Some("connect refused".into());
    }
    r
}

/// The store, the engine's queues and the table under test.
struct Model {
    store: Vec<HistorySummary>,
    next_id: i64,
    fake: Fake,
    /// Requests the engine has not answered yet.
    pending: Vec<Call>,
    /// Notices the fan-out has not forwarded yet.
    fanout: VecDeque<EngineNotice>,
    /// The UI channel.
    channel: VecDeque<EngineNotice>,
    p: Proxy,
    view: u16,
    t0: Instant,
    /// Selection and follow at the last settle, and whether the user moved
    /// since.
    last: Option<(Option<HistoryId>, bool)>,
    moved: bool,
    /// Whether answers may overtake the notices of rows they already see
    /// (the fan-out lags behind the store's readers).
    race: bool,
}

impl Model {
    fn new(n: i64, race: bool) -> Self {
        let fake = Fake::default();
        let mut p = Proxy::default();
        p.table.requery(Some(&fake));
        let mut m = Self {
            store: (1..=n).map(model_row).collect(),
            next_id: n + 1,
            fake,
            pending: Vec::new(),
            fanout: VecDeque::new(),
            channel: VecDeque::new(),
            p,
            view: 20,
            t0: Instant::now(),
            last: None,
            moved: true,
            race,
        };
        m.collect();
        m
    }

    /// Moves the table's new requests into the engine's queue.
    fn collect(&mut self) {
        self.pending.extend(self.fake.take());
    }

    fn answer(&mut self, k: usize) {
        if self.pending.is_empty() {
            return;
        }
        let c = self.pending.remove(k % self.pending.len());
        if let Some(notice) = self.respond(c) {
            self.channel.push_back(notice);
        }
    }

    /// The engine's answer to `c` from the store as it is now.
    fn respond(&self, c: Call) -> Option<EngineNotice> {
        Some(match c {
            Call::Count(id, q, at) => EngineNotice::HistoryCount {
                request: id,
                result: Ok(super::tally(
                    &self.store,
                    &q,
                    at.as_ref(),
                    (self.next_id > 1).then_some(self.next_id - 1),
                )),
            },
            Call::Query(id, q, at) => EngineNotice::HistoryPage {
                request: id,
                result: Ok(super::page_of(&self.store, &q)),
                tally: Some(super::tally(
                    &self.store,
                    &q,
                    at.as_ref(),
                    (self.next_id > 1).then_some(self.next_id - 1),
                )),
            },
            Call::Load(id, hid) => EngineNotice::HistoryRecord {
                request: id,
                result: Ok(self
                    .store
                    .iter()
                    .find(|r| r.id == hid)
                    .map(|s| Box::new(record(s)))),
            },
            _ => return None,
        })
    }

    /// A store change's notice: straight onto the UI channel, or (racing)
    /// into the fan-out, which forwards it later.
    fn notify(&mut self, n: EngineNotice) {
        if self.race {
            self.fanout.push_back(n);
        } else {
            self.channel.push_back(n);
        }
    }

    fn deliver(&mut self) {
        if let Some(n) = self.channel.pop_front() {
            let api: Option<&dyn HistoryApi> = Some(&self.fake);
            self.p.on_notice(&n, api, self.t0);
        }
        self.collect();
    }

    fn act(&mut self, a: Action) {
        self.moved = true;
        let mut cx = ToolCx::at(None, self.t0);
        let api: Option<&dyn HistoryApi> = Some(&self.fake);
        self.p.handle_with(&a, api, &mut cx);
        self.collect();
    }

    fn tick(&mut self) {
        let api: Option<&dyn HistoryApi> = Some(&self.fake);
        self.p
            .table
            .on_tick(self.t0 + Duration::from_secs(3600), api);
        self.p.sync_record(api);
        self.collect();
    }

    fn apply(&mut self, op: &Op) {
        match *op {
            Op::Insert(n) => {
                for _ in 0..n {
                    let r = model_row(self.next_id);
                    self.next_id += 1;
                    self.store.push(r.clone());
                    self.notify(EngineNotice::HistoryAdded {
                        summary: Box::new(r),
                        total: self.store.len() as u64,
                    });
                }
            }
            Op::Delete(k, n) => {
                if self.store.is_empty() {
                    return;
                }
                let at = usize::from(k) % self.store.len();
                let end = (at + usize::from(n)).min(self.store.len());
                self.store.drain(at..end);
                self.notify(EngineNotice::HistoryChanged {
                    total: self.store.len() as u64,
                });
            }
            Op::Answer(k) => self.answer(usize::from(k)),
            Op::Fanout => {
                if let Some(n) = self.fanout.pop_front() {
                    self.channel.push_back(n);
                }
            }
            Op::Deliver => self.deliver(),
            Op::Tick => self.tick(),
            Op::Resize(h) => {
                self.view = h;
                let api: Option<&dyn HistoryApi> = Some(&self.fake);
                self.p.table.set_view_rows(h, api);
                self.collect();
            }
            Op::Nav(n) => {
                self.moved = true;
                match n {
                    Nav::Up => self.act(Action::ScrollUp),
                    Nav::Down => self.act(Action::ScrollDown),
                    Nav::PageUp => self.act(Action::PageUp),
                    Nav::PageDown => self.act(Action::PageDown),
                    Nav::Home => self.act(Action::ScrollTop),
                    Nav::End => self.act(Action::ScrollBottom),
                    Nav::WheelUp => {
                        let api: Option<&dyn HistoryApi> = Some(&self.fake);
                        self.p.table.scroll_by(-3, api);
                        self.collect();
                    }
                    Nav::WheelDown => {
                        let api: Option<&dyn HistoryApi> = Some(&self.fake);
                        self.p.table.scroll_by(3, api);
                        self.collect();
                    }
                    Nav::Newest => self.act(Action::History(HistoryAction::Newest)),
                    Nav::FilterClientError => self.act(Action::History(HistoryAction::Filter(
                        FilterToggle::Status(StatusClass::ClientError),
                    ))),
                    Nav::ToggleDir => self.act(Action::History(HistoryAction::ToggleSortDir)),
                    Nav::SortStatus => self.act(Action::History(HistoryAction::SortBy(
                        HistoryColumn::Status,
                    ))),
                    Nav::Click(y) => {
                        let i = self.p.table.offset() + u64::from(y % self.view.max(1));
                        let api: Option<&dyn HistoryApi> = Some(&self.fake);
                        self.p.table.select(i, api);
                        self.collect();
                    }
                }
            }
            Op::Settle => self.settle(),
        }
    }

    /// Runs everything to quiescence, then checks the invariants.
    fn settle(&mut self) {
        for _ in 0..1000 {
            self.collect();
            while let Some(n) = self.fanout.pop_front() {
                self.channel.push_back(n);
            }
            while !self.pending.is_empty() {
                self.answer(0);
            }
            if self.channel.is_empty() {
                self.tick();
                if self.pending.is_empty() && self.channel.is_empty() {
                    break;
                }
            }
            while !self.channel.is_empty() {
                self.deliver();
            }
        }
        assert!(
            self.pending.is_empty() && self.channel.is_empty(),
            "the table keeps asking"
        );
        self.check();
    }

    fn check(&mut self) {
        let t = &self.p.table;
        let mut q = hexe_core::history::HistoryQuery::default();
        t.filter.apply(&mut q);
        q.sort = (sort_column(t.sort().0).unwrap_or_default(), t.sort().1);
        let want: Vec<HistoryId> = matching(&self.store, &q).iter().map(|r| r.id).collect();
        let m = want.len() as u64;
        assert_eq!(t.matched(), Some(m), "the count agrees with the store");
        assert!(t.cached() <= CACHE_ROWS, "window bound: {}", t.cached());

        // Every cached row sits at its index in the store's order, and the
        // window holds nothing outside 0..m.
        let mut seen = HashSet::new();
        let mut inside = 0;
        for (i, id) in want.iter().enumerate() {
            if let Some(r) = t.row(i as u64) {
                assert_eq!(r.id, *id, "row {i} of {m}");
                assert!(seen.insert(r.id), "duplicate {}", r.id);
                inside += 1;
            }
        }
        assert_eq!(inside, t.cached(), "window rows past the end");

        // The viewport has no gaps.
        let end = (t.offset() + u64::from(self.view.max(1))).min(m);
        for i in t.offset()..end {
            assert!(t.row(i).is_some(), "gap at {i} (offset {})", t.offset());
        }

        // The selection is consistent.
        if let Some(s) = t.selected() {
            assert!(s < m, "selection {s} past {m}");
            if let Some(r) = t.row(s) {
                assert_eq!(t.selected_id(), Some(r.id), "selected id at {s}");
            }
        }

        // Following: the viewport is on the newest row (follow never moves
        // the selection; it stops before scrolling it out of view).
        if t.follow() && m > 0 {
            let view = u64::from(self.view.max(1));
            match t.newest_at_bottom() {
                Some(true) => assert_eq!(t.offset(), m.saturating_sub(view), "follow"),
                Some(false) => assert_eq!(t.offset(), 0, "follow"),
                None => {}
            }
        }

        // Without user moves, a selected row that still exists stays
        // selected, following or not, in either order (B7 review finding
        // 2, UX request 1).
        if let Some((Some(id), _)) = self.last {
            if !self.moved && want.contains(&id) {
                assert_eq!(t.selected_id(), Some(id), "the selection kept its row");
            }
        }
        self.last = Some((t.selected_id(), t.follow()));
        self.moved = false;
    }
}

fn run(initial: i64, ops: &[Op], race: bool) {
    let mut m = Model::new(initial, race);
    m.settle();
    for op in ops {
        m.apply(op);
    }
    m.settle();
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    /// Random inserts and deletes interleaved with out-of-order engine
    /// answers and navigation: once settled, the window agrees with the
    /// store, the viewport has no gaps or duplicates, the selection is
    /// consistent and an untouched selection keeps its row.
    #[test]
    fn the_window_agrees_with_the_store_once_settled(
        initial in prop_oneof![Just(0i64), 1i64..50, 700i64..1500],
        ops in prop::collection::vec(op(), 1..120),
    ) {
        run(initial, &ops, false);
    }

    /// B7 findings 1 and 2 (see the review): answers that overtake the
    /// notices of rows they already include (the fan-out lags behind the
    /// store's readers) must not double-count rows, and a burst must not
    /// move the selection to another row in either order. Fixed with
    /// `HistoryStore::tally_matching` (highest id counted, position of
    /// the selected row).
    #[test]
    fn the_window_agrees_with_the_store_even_when_answers_overtake_notices(
        initial in prop_oneof![Just(0i64), 1i64..50, 700i64..1500],
        ops in prop::collection::vec(op(), 1..120),
    ) {
        run(initial, &ops, true);
    }
}

/// How the user left the table before a steady stream of traffic.
#[derive(Debug, Clone, Copy)]
enum Setup {
    /// `#` ascending, the newest row selected, following.
    FollowAsc,
    /// `#` descending, the newest (top) row selected, following.
    FollowDesc,
    /// Filtered to 4xx, `#` ascending, the newest row selected.
    FilteredFollow,
    /// `#` ascending, the oldest row selected (not following).
    ScrolledAway,
    /// Sorted by status, a row near the top selected.
    StatusAsc,
    /// Sorted by status descending, a row near the bottom selected.
    StatusDesc,
}

/// Engine calls (counts and pages) per second of fake time while 200
/// rows/s arrive for 10 s and for 3 s after. The fan-out lags 7 ms behind
/// the store, so every answer overtakes notices, and answers take 3-6 ms,
/// so no count ever covers the newest row while traffic flows. Once the
/// traffic stops the table settles: the window agrees with the store and
/// the selection kept its row (checked by [`Model::settle`]).
fn steady_stream(setup: Setup, every_ms: u64) -> Vec<usize> {
    let mut m = Model::new(1_000, true);
    m.settle();
    let history = |a| Action::History(a);
    match setup {
        Setup::FollowAsc => m.act(Action::ScrollBottom),
        Setup::FollowDesc => {
            m.act(history(HistoryAction::ToggleSortDir));
            m.settle();
            m.act(Action::ScrollTop);
        }
        Setup::FilteredFollow => {
            m.act(history(HistoryAction::Filter(FilterToggle::Status(
                StatusClass::ClientError,
            ))));
            m.settle();
            m.act(Action::ScrollBottom);
        }
        Setup::ScrolledAway => m.act(Action::ScrollTop),
        Setup::StatusAsc | Setup::StatusDesc => {
            m.act(history(HistoryAction::SortBy(HistoryColumn::Status)));
            if matches!(setup, Setup::StatusDesc) {
                m.act(history(HistoryAction::SortBy(HistoryColumn::Status)));
            }
            m.settle();
            m.act(Action::ScrollTop);
            m.settle();
            for _ in 0..3 {
                m.act(Action::PageDown);
                m.settle();
            }
        }
    }
    m.settle();
    assert!(m.p.table.selected_id().is_some(), "{setup:?}: a selection");

    let t0 = m.t0;
    let mut inflight: Vec<(u64, Call)> = Vec::new();
    let mut lagged: VecDeque<(u64, EngineNotice)> = VecDeque::new();
    let mut per_sec = vec![0usize; 13];
    let mut seq = 0u64;
    const STREAM_MS: u64 = 10_000;
    for ms in 0..STREAM_MS + 3_000 {
        let now = t0 + Duration::from_millis(ms);
        if ms < STREAM_MS && ms % every_ms == 0 {
            let r = model_row(m.next_id);
            m.next_id += 1;
            m.store.push(r.clone());
            lagged.push_back((
                ms + 7,
                EngineNotice::HistoryAdded {
                    summary: Box::new(r),
                    total: m.store.len() as u64,
                },
            ));
        }
        while lagged.front().is_some_and(|(due, _)| *due <= ms) {
            if let Some((_, n)) = lagged.pop_front() {
                let api: Option<&dyn HistoryApi> = Some(&m.fake);
                m.p.on_notice(&n, api, now);
            }
        }
        let (due, rest): (Vec<_>, Vec<_>) = inflight.into_iter().partition(|(d, _)| *d <= ms);
        inflight = rest;
        for (_, c) in due {
            if let Some(n) = m.respond(c) {
                let api: Option<&dyn HistoryApi> = Some(&m.fake);
                m.p.on_notice(&n, api, now);
            }
        }
        let api: Option<&dyn HistoryApi> = Some(&m.fake);
        m.p.table.on_tick(now, api);
        m.p.sync_record(api);
        for c in m.fake.take() {
            if matches!(c, Call::Count(..) | Call::Query(..)) {
                per_sec[(ms / 1000) as usize] += 1;
            }
            seq += 1;
            inflight.push((ms + 3 + seq % 4, c));
        }
    }
    assert!(inflight.is_empty() && lagged.is_empty(), "{setup:?}: quiet");
    // Nothing moved the selection; the model checks it kept its row.
    m.moved = false;
    m.settle();
    per_sec
}

/// Runs [`steady_stream`] at 1000 and 200 rows/s for each setup and checks
/// the per-second call bound: a refresh is a count, a page, at most one
/// recount and refetch, plus slack, every [`LIVE_REFRESH`].
fn assert_bounded_streams(setups: &[Setup]) {
    let refreshes = (Duration::from_secs(1).as_millis() / LIVE_REFRESH.as_millis()) as usize;
    let bound = refreshes * 6;
    for &setup in setups {
        for every_ms in [1, 5] {
            let per_sec = steady_stream(setup, every_ms);
            println!("{setup:?}, a row every {every_ms} ms: calls per second {per_sec:?}");
            let worst = per_sec.iter().copied().max().unwrap_or(0);
            assert!(
                worst <= bound,
                "{setup:?}, a row every {every_ms} ms: {worst} calls in a second \
                 (bound {bound}): {per_sec:?}"
            );
            assert!(
                per_sec[11..].iter().all(|n| *n == 0),
                "{setup:?}: still asking after the traffic stopped: {per_sec:?}"
            );
        }
    }
}

/// Load (B7 re-review): continuous traffic must not turn "a page counted
/// from the end is fetched again until a count covers it" into a query
/// loop. Sorted by `#` (following, filtered or scrolled away) the table
/// asks a bounded number of times per second, goes quiet within a second
/// after the traffic stops, converges and keeps the selected row.
#[test]
fn a_steady_stream_costs_bounded_queries_and_converges() {
    assert_bounded_streams(&[
        Setup::FollowAsc,
        Setup::FollowDesc,
        Setup::FilteredFollow,
        Setup::ScrolledAway,
    ]);
}

/// Regression (B7 re-review finding 1): the same under a sort with no
/// newest end. Every `Replace` page there was "shifted" when its snapshot
/// was newer than the count, and the recount it triggered was not
/// debounced, so while traffic flowed count -> page -> recount -> page ran
/// at query latency: about 225 calls/s at 1000 rows/s and 32/s at 200
/// rows/s here (bound 24). Fixed by pages carrying their own tally.
#[test]
fn a_steady_stream_costs_bounded_queries_in_any_sort() {
    assert_bounded_streams(&[Setup::StatusAsc, Setup::StatusDesc]);
}

/// Regression (B7 review): a record load that answers "deleted" (or fails)
/// was re-requested at once, forever, while the row stayed selected.
#[test]
fn a_failed_record_load_is_not_retried_in_a_loop() {
    for result in [Ok(None), Err("history database is locked".to_owned())] {
        let all = rows(5);
        let fake = Fake::default();
        let mut p = super::loaded(&all, &fake);
        let mut cx = ToolCx::default();
        p.handle_with(&Action::ScrollTop, Some(&fake), &mut cx);
        let load = fake.take().into_iter().find_map(|c| match c {
            Call::Load(id, _) => Some(id),
            _ => None,
        });
        let Some(request) = load else {
            panic!("selecting a row loads its record");
        };
        p.on_notice(
            &EngineNotice::HistoryRecord {
                request,
                result: result.clone(),
            },
            Some(&fake),
            Instant::now(),
        );
        assert!(
            !fake.take().iter().any(|c| matches!(c, Call::Load(..))),
            "{result:?}: not asked again"
        );
        // Moving away and back asks again.
        p.handle_with(&Action::ScrollDown, Some(&fake), &mut cx);
        super::serve(&mut p, &fake, &all);
        p.handle_with(&Action::ScrollUp, Some(&fake), &mut cx);
        assert!(fake.take().iter().any(|c| matches!(c, Call::Load(..))));
    }
}

/// Characters that must never reach a terminal cell raw.
fn assert_clean_screen(screen: &str, what: &str) {
    let bad: Vec<String> = screen
        .chars()
        .filter(|c| *c != '\n' && hexe_core::http::display::is_hidden_char(*c))
        .map(|c| format!("U+{:04X}", u32::from(c)))
        .collect();
    assert!(bad.is_empty(), "{what}: raw {bad:?} on screen\n{screen}");
}

/// Security (B7 review): hostile host, method, URL, title, comment, tool
/// name and error text, in every column, the message panes and their
/// titles, the "N of M" title, the filter bar (open and echoed), the
/// comment field and the delete dialog, all render without controls,
/// bidi overrides, zero-width or combining characters.
#[test]
fn hostile_text_renders_escaped_everywhere() {
    use hexe_core::history::{HistoryOutcome, ToolSource};
    const H: &str = "\x1b[2J\u{202e}\u{200b}\u{9b}\x07e\u{301}\u{2066}";
    let mut evil = row(2);
    evil.host = format!("evil{H}.example");
    evil.method = format!("GET{H}");
    evil.url = format!("/a{H}b?x={H}");
    evil.title = Some(format!("t{H}"));
    evil.comment = Some(format!("c{H}"));
    evil.source = ToolSource::Tool(format!("ffuf{H}"));
    let mut failed = row(3);
    failed.host = format!("f{H}");
    failed.status = None;
    failed.outcome = HistoryOutcome::Failed;
    failed.error = Some(format!("tls{H}"));
    failed.response_len = None;
    let all = vec![row(1), evil, failed];
    let fake = Fake::default();
    let mut p = super::loaded(&all, &fake);
    let mut cx = ToolCx::default();
    // Select the hostile row so its record fills the panes.
    p.handle_with(&Action::ScrollTop, Some(&fake), &mut cx);
    p.handle_with(&Action::ScrollDown, Some(&fake), &mut cx);
    super::serve(&mut p, &fake, &all);
    assert_eq!(p.table.selected_id(), Some(HistoryId(2)));
    let mut s = super::state_with(p);
    for (w, h) in [(200u16, 60u16), (120, 40), (80, 24)] {
        let (screen, _) = super::draw(&mut s, w, h);
        assert_clean_screen(&screen, &format!("table {w}x{h}"));
        assert!(screen.contains("evil"), "{screen}");
    }

    // Filter bar: pasted hostile text, open and echoed, with "N of M".
    s.apply(Action::Search);
    s.apply(Action::Paste(format!("a{H}")));
    let (screen, _) = super::draw(&mut s, 200, 60);
    assert_clean_screen(&screen, "filter open");
    // Enter keeps the text (Esc would restore the empty filter).
    s.apply(Action::Confirm);
    let (screen, _) = super::draw(&mut s, 200, 60);
    assert_clean_screen(&screen, "filter echoed");

    // The comment field and the delete dialog.
    s.apply(Action::History(HistoryAction::Comment));
    s.apply(Action::Paste(format!("mine{H}")));
    let (screen, _) = super::draw(&mut s, 200, 60);
    assert_clean_screen(&screen, "comment field");
    s.apply(Action::Cancel);
    s.apply(Action::History(HistoryAction::Delete));
    let (screen, _) = super::draw(&mut s, 200, 60);
    assert_clean_screen(&screen, "delete dialog");
}

/// Security (B7 review): the failed-request line quotes the engine's
/// error text, which can carry upstream bytes.
#[test]
fn a_hostile_error_line_renders_escaped() {
    use hexe_core::history::HistoryOutcome;
    let mut failed = row(1);
    failed.status = None;
    failed.outcome = HistoryOutcome::Failed;
    failed.error = Some("tls\x1b[2J\u{202e}gpj".into());
    failed.response_len = None;
    let all = vec![failed];
    let fake = Fake::default();
    let mut p = super::loaded(&all, &fake);
    let mut cx = ToolCx::default();
    p.handle_with(&Action::ScrollTop, Some(&fake), &mut cx);
    // A record without a response.
    let load = fake.take().into_iter().find_map(|c| match c {
        Call::Load(id, _) => Some(id),
        _ => None,
    });
    let Some(request) = load else {
        panic!("selecting loads the record");
    };
    let mut rec = record(&all[0]);
    rec.response = None;
    p.on_notice(
        &EngineNotice::HistoryRecord {
            request,
            result: Ok(Some(Box::new(rec))),
        },
        Some(&fake),
        Instant::now(),
    );
    let mut s = super::state_with(p);
    let (screen, _) = super::draw(&mut s, 120, 40);
    assert!(screen.contains("Request failed: tls"), "{screen}");
    assert_clean_screen(&screen, "error line");
}

/// The coordinator's C3 check: the embedded editors are read-only, so
/// deferred highlighting (which needs `Editor::tick` from a host timer)
/// can never start in them; typing, pasting and undo are all refused.
#[test]
fn the_message_editors_never_wait_for_a_highlight_tick() {
    let all = rows(3);
    let fake = Fake::default();
    let mut p = super::loaded(&all, &fake);
    let mut cx = ToolCx::default();
    p.handle_with(&Action::ScrollTop, Some(&fake), &mut cx);
    super::serve(&mut p, &fake, &all);
    for _ in 0..2 {
        p.handle_with(&Action::FocusNext, Some(&fake), &mut cx);
        for a in [
            super::key('x'),
            Action::Paste("y".repeat(300 * 1024)),
            Action::Undo,
        ] {
            p.handle_with(&a, Some(&fake), &mut cx);
        }
        let Some(l) = p.loaded.as_ref() else {
            panic!("record loaded");
        };
        assert!(!l.request.highlight_pending());
        assert!(l.response.as_ref().is_none_or(|e| !e.highlight_pending()));
    }
}

/// Load (B7 review): 10k rows filtered to 2k, 1000 live rows arriving in
/// one burst, then frames at 200x60. Drawing touches only the viewport,
/// the burst costs one recount, and memory stays within the window.
/// Prints the frame cost; asserts only a very generous bound.
#[test]
fn a_burst_on_a_large_filtered_history_stays_cheap() {
    let mut all = rows(10_000);
    let fake = Fake::default();
    let mut p = super::loaded(&all, &fake);
    let mut cx = ToolCx::default();
    p.handle_with(
        &Action::History(HistoryAction::Filter(FilterToggle::Status(
            StatusClass::ClientError,
        ))),
        Some(&fake),
        &mut cx,
    );
    super::serve(&mut p, &fake, &all);
    assert_eq!(p.table.matched(), Some(2_000));
    let t0 = Instant::now();
    let started = Instant::now();
    for id in 10_001..=11_000 {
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
    let burst = started.elapsed();
    assert!(fake.take().is_empty(), "nothing per row");
    p.table.on_tick(t0 + Duration::from_secs(1), Some(&fake));
    let calls = super::serve(&mut p, &fake, &all);
    assert_eq!(super::Fake::counts(&calls), 1, "one recount per burst");
    assert_eq!(p.table.matched(), Some(2_200));
    assert!(p.table.cached() <= CACHE_ROWS);

    let mut s = super::state_with(p);
    let started = Instant::now();
    let frames = 50u32;
    for _ in 0..frames {
        let _ = super::draw(&mut s, 200, 60);
    }
    // `draw` renders twice per call.
    let frame = started.elapsed() / (frames * 2);
    println!("burst of 1000 notices: {burst:?}; frame at 200x60: {frame:?}");
    assert!(frame < Duration::from_millis(250), "{frame:?} per frame");
}

/// Send to Recast/Ritual (B7 review): an HTTPS row on an IPv6 host and
/// a non-default port keeps scheme, host and port, and a request larger
/// than the view limit is sent whole, not as the truncated view.
#[test]
fn send_carries_the_whole_request_and_the_recorded_target() {
    use hexe_core::net::Scheme;
    let mut r = row(2);
    r.scheme = Scheme::Https;
    r.host = "::1".into();
    r.port = 8443;
    let all = vec![r];
    let fake = Fake::default();
    let mut p = super::loaded(&all, &fake);
    let mut cx = ToolCx::default();
    p.handle_with(&Action::ScrollTop, Some(&fake), &mut cx);
    let load = fake.take().into_iter().find_map(|c| match c {
        Call::Load(id, _) => Some(id),
        _ => None,
    });
    let Some(request) = load else {
        panic!("selecting loads the record");
    };
    let mut rec = record(&all[0]);
    let big = format!(
        "POST / HTTP/1.1\r\nHost: [::1]:8443\r\nContent-Length: {n}\r\n\r\n{}",
        "a".repeat(VIEW_LIMIT + 10),
        n = VIEW_LIMIT + 10
    );
    rec.request = hexe_core::http::HttpMessage::request(big.clone().into_bytes());
    p.on_notice(
        &EngineNotice::HistoryRecord {
            request,
            result: Ok(Some(Box::new(rec))),
        },
        Some(&fake),
        Instant::now(),
    );
    for action in [Action::SendToRecast, Action::SendToRitual] {
        let mut cx = ToolCx::default();
        p.handle_with(&action, Some(&fake), &mut cx);
        let reqs = cx.take_requests();
        let (request, target) = match reqs.as_slice() {
            [AppRequest::SendToRecast { request, target }]
            | [AppRequest::SendToRitual {
                request, target, ..
            }] => (request, target),
            other => panic!("{other:?}"),
        };
        assert_eq!(request.len(), big.len(), "the whole request");
        assert_eq!(
            (target.scheme, target.host.as_str(), target.port),
            (Scheme::Https, "::1", 8443)
        );
    }
}
