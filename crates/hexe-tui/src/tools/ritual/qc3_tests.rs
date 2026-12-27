//! QC3 tests: the baseline row, per-row W / L / `Δ` / `◆`, outliers, Scry
//! marks and Send to Recast before a row's record loaded. State-level tests
//! of [`Results`], then whole runs of the built-in `bytes-00-ff` Quick Cast
//! with the real engine against a loopback "shop" whose answer changes for a
//! handful of bytes (a status flip, a longer page, a reflection, a slow
//! one, a Canary token), snapshotted at 80×24 and 120×40.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hexe_core::canary::{Canary, CanaryEngine, CanaryId};
use hexe_core::history::{HistoryId, ToolSource};
use hexe_core::http::{HttpMessage, Span};
use hexe_core::matcher::hit::TransactionId;
use hexe_core::net::{Scheme, Target};
use hexe_core::ritual::metrics::{
    BaselineDiff, DiffClass, OutlierFlags, Reflection, ResponseMetrics,
};
use hexe_core::ritual::AttackResult;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::actions::{ResultColumn, ResultFilter, RitualCmd};
use super::results::Results;
use super::*;
use crate::testkit::{App, RealEngine};

// ---- state level -----------------------------------------------------------

fn diff(class: DiffClass, similarity: u16, delta: u64) -> Option<BaselineDiff> {
    Some(BaselineDiff {
        class,
        similarity: Some(similarity),
        length_delta: Some(delta),
        status_changed: false,
    })
}

/// A payload row: status 200, length 500, 5 ms, `=` unless changed.
fn row(index: u64) -> AttackResult {
    AttackResult {
        position: Some(0),
        payloads: vec![format!("p{index}").into_bytes()],
        status: Some(200),
        length: Some(500),
        time_ms: Some(5),
        history_id: Some(HistoryId(100 + index as i64)),
        metrics: Some(ResponseMetrics {
            words: 80,
            lines: 12,
        }),
        diff: diff(DiffClass::Same, 1000, 0),
        ..AttackResult::new(index)
    }
}

fn baseline() -> AttackResult {
    AttackResult {
        baseline: true,
        status: Some(200),
        length: Some(500),
        time_ms: Some(5),
        history_id: Some(HistoryId(99)),
        diff: Some(BaselineDiff::baseline()),
        ..AttackResult::new(0)
    }
}

fn shown(r: &Results) -> Vec<String> {
    (0..r.shown())
        .filter_map(|p| r.row(p))
        .map(|x| {
            if x.baseline {
                "base".to_owned()
            } else {
                x.index.to_string()
            }
        })
        .collect()
}

/// Ten payload rows around a baseline: 3 is a status flip, 5 a long page,
/// 7 reflected, 8 slow.
fn varied() -> Results {
    let mut r = Results::default();
    for i in 0..10 {
        let mut x = row(i);
        match i {
            3 => {
                x.status = Some(500);
                x.diff = Some(BaselineDiff {
                    status_changed: true,
                    ..BaselineDiff::baseline()
                });
                if let Some(d) = x.diff.as_mut() {
                    d.class = DiffClass::Differs;
                }
            }
            5 => {
                x.length = Some(900);
                x.diff = diff(DiffClass::Differs, 700, 400);
            }
            7 => {
                x.reflected = Reflection {
                    raw: false,
                    encoded: true,
                };
                x.diff = diff(DiffClass::Slight, 950, 8);
            }
            8 => x.time_ms = Some(800),
            _ => {}
        }
        r.push(x);
        if i == 4 {
            // The baseline arrives first in a real run; out of order here
            // to show that it is pinned whatever happens.
            r.push(baseline());
        }
    }
    r.settle_rows();
    r
}

#[test]
fn the_baseline_is_pinned_first_and_not_counted() {
    let mut r = varied();
    assert_eq!(r.total(), 11);
    assert_eq!(r.requests(), 10, "the baseline is not a payload request");
    assert_eq!(shown(&r).first().map(String::as_str), Some("base"));
    for col in [ResultColumn::Length, ResultColumn::Diff, ResultColumn::Time] {
        r.sort_by(col);
        assert_eq!(shown(&r)[0], "base", "{col:?}");
        r.reverse();
        assert_eq!(shown(&r)[0], "base", "{col:?} reversed");
    }
    // Every filter lets the baseline through; the title counts the rest.
    r.toggle(ResultFilter::Errors);
    assert_eq!(shown(&r), ["base"]);
    assert_eq!(r.shown_requests(), 0);
}

#[test]
fn sort_by_diff_orders_by_distance_from_the_baseline() {
    let mut r = varied();
    r.sort_by(ResultColumn::Diff);
    let order = shown(&r);
    // Most different first: the two `≠` (the dissimilar page before the
    // status-only flip), then `~`, then the `=` rows by number.
    assert_eq!(order[..4], ["base", "5", "3", "7"]);
    assert_eq!(order[4], "0");
}

#[test]
fn outliers_are_flagged_counted_filtered_and_jumped_to() {
    let mut r = varied();
    let flags = |r: &Results, idx: u64| {
        (0..r.shown())
            .find(|&p| r.row(p).is_some_and(|x| !x.baseline && x.index == idx))
            .map(|p| r.outlier_at(p))
            .unwrap_or_default()
    };
    assert_eq!(flags(&r, 3), OutlierFlags::STATUS);
    assert_eq!(flags(&r, 5), OutlierFlags::LENGTH);
    assert_eq!(flags(&r, 8), OutlierFlags::TIME);
    assert!(flags(&r, 7).is_empty(), "within the length margin");
    assert_eq!(r.outlier_count(), 3);
    r.toggle(ResultFilter::Outliers);
    assert_eq!(shown(&r), ["base", "3", "5", "8"]);
    r.clear_filters();
    // Jumps wrap and skip the rest.
    r.select(0, 10);
    assert!(r.jump_outlier(true, 10));
    assert_eq!(r.selected_row().map(|x| x.index), Some(3));
    assert!(r.jump_outlier(true, 10));
    assert!(r.jump_outlier(true, 10));
    assert_eq!(r.selected_row().map(|x| x.index), Some(8));
    assert!(r.jump_outlier(true, 10), "wraps");
    assert_eq!(r.selected_row().map(|x| x.index), Some(3));
    assert!(r.jump_outlier(false, 10), "back wraps");
    assert_eq!(r.selected_row().map(|x| x.index), Some(8));
    // A tiny run has none to jump to.
    let mut tiny = Results::default();
    tiny.push(row(0));
    tiny.settle_rows();
    assert!(!tiny.jump_outlier(true, 10));
}

#[test]
fn differs_and_reflected_filters_and_the_canary_index() {
    let mut r = varied();
    r.toggle(ResultFilter::Differs);
    assert_eq!(shown(&r), ["base", "3", "5", "7"]);
    r.clear_filters();
    r.toggle(ResultFilter::Reflected);
    assert_eq!(shown(&r), ["base", "7"]);
    // Row 2's transaction gets a Canary hit: the filter follows after a
    // poll, which only reads what is new since its cursor.
    let token = CanaryId::parse("cnry_AAAAbbbb11").unwrap();
    let engine = CanaryEngine::with_canaries(vec![Canary::new(token.clone(), "t")]);
    assert!(!r.poll_canary(Some(&engine)), "nothing yet");
    engine.scan(
        TransactionId(102),
        &ToolSource::Ritual,
        b"GET / HTTP/1.1\r\n\r\n",
        Some(token.as_bytes()),
    );
    assert!(r.poll_canary(Some(&engine)));
    assert_eq!(shown(&r), ["base", "2", "7"]);
    assert!(!r.poll_canary(Some(&engine)), "idempotent");
    // A row that arrives after its hit is checked when it lands.
    let mut late = row(20);
    late.history_id = Some(HistoryId(500));
    engine.scan(
        TransactionId(500),
        &ToolSource::Ritual,
        token.as_bytes(),
        None,
    );
    assert!(!r.poll_canary(Some(&engine)), "txn 500 has no row yet");
    r.push(late);
    assert!(r.poll_canary(Some(&engine)), "the fresh row is looked up");
    assert_eq!(shown(&r), ["base", "2", "7", "20"]);
}

/// A selected row that leaves the list without a key press (the Canary set
/// is replaced while `payload came back` is picked) hands the selection on,
/// and the viewers show the row that has it now.
#[test]
fn the_viewers_follow_a_selection_that_moved_by_itself() {
    let token = CanaryId::parse("cnry_AAAAbbbb11").unwrap();
    let engine = CanaryEngine::with_canaries(vec![Canary::new(token.clone(), "t")]);
    engine.scan(
        TransactionId(102),
        &ToolSource::Ritual,
        token.as_bytes(),
        None,
    );
    let mut hit = row(1);
    hit.history_id = Some(HistoryId(102));
    let mut back = row(2);
    back.history_id = None;
    back.error = Some("two".into());
    back.reflected = Reflection {
        raw: true,
        encoded: false,
    };
    let mut i = Ritual::default();
    let send = AppRequest::SendToRitual {
        request: HttpMessage::request(b"GET /?q=x HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec()),
        target: Target::new(Scheme::Https, "a.test", 443),
        positions: std::iter::once(8..9).collect(),
    };
    assert!(i.receive(&send, &mut ToolCx::new(None)));
    let t = i.tab_mut().unwrap();
    t.view = RitualView::Results;
    t.results.push(hit);
    t.results.push(back);
    t.results.settle_rows();
    t.results.poll_canary(Some(&engine));
    t.results.set_pick(super::results::Pick::Reflected);
    t.results.select(0, 10);
    assert_eq!(t.results.selected_row().map(|r| r.index), Some(1));
    i.load_selected(&mut ToolCx::new(None));
    assert_eq!(i.tab().unwrap().viewer_note, None);

    engine.remove_canary(&token);
    let t = i.tab_mut().unwrap();
    assert!(t.results.poll_canary(Some(&engine)));
    assert_eq!(t.results.selected_row().map(|r| r.index), Some(2));
    i.pump(&mut ToolCx::new(None));
    assert_eq!(i.tab().unwrap().viewer_note.as_deref(), Some("✗ two"));
}

#[test]
fn marks_follow_scry_rules_and_go_with_the_results() {
    let mut r = varied();
    r.select(1, 10); // row 0
    assert_eq!(
        r.toggle_mark(),
        Some(crate::scry::marks::Toggle::Marked(Slot::A))
    );
    r.select(2, 10);
    assert_eq!(
        r.toggle_mark(),
        Some(crate::scry::marks::Toggle::Marked(Slot::B))
    );
    r.select(3, 10);
    assert_eq!(r.toggle_mark(), Some(crate::scry::marks::Toggle::Full));
    // Unmarking A promotes B.
    r.select(1, 10);
    assert_eq!(r.toggle_mark(), Some(crate::scry::marks::Toggle::Unmarked));
    assert_eq!(r.mark_at(2), Some(Slot::A));
    // Compare with baseline replaces the marks: baseline A, selection B.
    r.select(4, 10);
    assert!(r.mark_with_baseline());
    let marked: Vec<bool> = r.marked_rows().iter().map(|x| x.baseline).collect();
    assert_eq!(marked, [true, false]);
    assert_eq!(r.mark_at(0), Some(Slot::A));
    assert_eq!(r.mark_at(4), Some(Slot::B));
    // On the baseline itself there is nothing to compare with.
    r.select(0, 10);
    assert!(!r.mark_with_baseline());
    // A new start prunes them.
    r.clear();
    assert_eq!(r.marked(), 0);
}

/// QC3 acceptance: 100,000 rows arriving in 100 batches, each followed by
/// the per-batch outlier pass and a Canary poll, then one frame drawn: all
/// bounded (no per-row rebuild, no per-frame pass over every row).
#[test]
fn a_hundred_thousand_rows_stay_responsive() {
    let start = std::time::Instant::now();
    let mut r = Results::default();
    r.push(baseline());
    let engine = CanaryEngine::new();
    for batch in 0..100u64 {
        for i in 0..1_000u64 {
            let n = batch * 1_000 + i;
            let mut x = row(n);
            if n % 997 == 0 {
                x.status = Some(500);
            }
            x.time_ms = Some(3 + n % 5);
            r.push(x);
        }
        r.settle_rows();
        r.poll_canary(Some(&engine));
    }
    assert_eq!(r.requests(), 100_000);
    assert!(r.outlier_count() > 90);
    r.toggle(ResultFilter::Outliers);
    // As the engine's blocking pool does it: the filter holds once it lands.
    let job = r.take_job().unwrap();
    let (order, shapes) = job.run();
    r.land(order, shapes);
    assert!(!r.busy());
    let shown = r.shown_requests();
    assert!(shown > 90 && shown < 1_000, "{shown}");
    let rows = start.elapsed();
    assert!(rows < Duration::from_secs(30), "rows took {rows:?}");
    // One frame of a tab holding them draws only what is on screen.
    let mut i = Ritual::default();
    let send = AppRequest::SendToRitual {
        request: HttpMessage::request(b"GET /?q=x HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec()),
        target: Target::new(Scheme::Https, "a.test", 443),
        positions: std::iter::once(8..9).collect(),
    };
    assert!(i.receive(&send, &mut ToolCx::new(None)));
    if let Some(t) = i.tab_mut() {
        t.results = r;
        t.view = RitualView::Results;
    }
    let mut app = App::sized(120, 40);
    app.install(Box::new(i));
    let frame = std::time::Instant::now();
    app.act(Action::SelectTab(crate::tools::tab::TabId(3)));
    app.keys("down down down");
    let drawn = frame.elapsed();
    assert!(drawn < Duration::from_secs(5), "frames took {drawn:?}");
    assert!(app.screen().contains("filter: "), "{}", app.screen());
}

// ---- the real engine ---------------------------------------------------------

const SHOP: &str = "<html><head><title>Shop</title></head><body><h1>Welcome to the shop</h1>\n\
<p>Browse our catalogue of fine goods. Nothing on this page changes\n\
between two requests, so every difference is the payload's doing.</p>\n";

const LONG: &str = "<p>Special offer: the query matched our promotions table, so here is a\n\
long paragraph of extra marketing text that makes this page noticeably\n\
longer than the others, well past any noise margin.</p>\n";

/// A loopback origin: the shop page for every `q`, except `%41` (500),
/// `%42` (a longer page), `%43` (echoes `q`), `%44` (450 ms late), `%2D`
/// (carries `token`; `-` is never in a base62 token, so its row's `r` cannot
/// come and go with the random token). Counts requests; closes after each.
pub(super) struct Shop {
    pub(super) addr: SocketAddr,
    pub(super) served: Arc<AtomicUsize>,
}

pub(super) async fn shop_origin(token: String) -> Shop {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = Arc::new(AtomicUsize::new(0));
    let (count, token) = (Arc::clone(&served), Arc::new(token));
    tokio::spawn(async move {
        while let Ok((s, _)) = listener.accept().await {
            let (count, token) = (Arc::clone(&count), Arc::clone(&token));
            tokio::spawn(answer(s, count, token));
        }
    });
    Shop { addr, served }
}

async fn answer(mut s: TcpStream, count: Arc<AtomicUsize>, token: Arc<String>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 65_536 {
        match s.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    count.fetch_add(1, Ordering::SeqCst);
    let line = String::from_utf8_lossy(&buf)
        .lines()
        .next()
        .unwrap_or("")
        .to_owned();
    let q = line
        .split("q=")
        .nth(1)
        .and_then(|r| r.split(' ').next())
        .unwrap_or("")
        .to_owned();
    let (status, extra) = match q.as_str() {
        "%41" => ("500 Internal Server Error", String::new()),
        "%42" => ("200 OK", LONG.to_owned()),
        "%43" => ("200 OK", format!("<p>You searched for {q}</p>\n")),
        "%2D" => ("200 OK", format!("<p>ref {token}</p>\n")),
        _ => ("200 OK", String::new()),
    };
    if q == "%44" {
        tokio::time::sleep(Duration::from_millis(450)).await;
    }
    let body = format!("{SHOP}{extra}</body></html>\n");
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(resp.as_bytes()).await;
}

pub(super) fn ritual(app: &mut App) -> &mut Ritual {
    app.state
        .tools
        .get_mut(ToolId::Ritual.index())
        .and_then(|t| t.as_any_mut())
        .and_then(|a| a.downcast_mut::<Ritual>())
        .unwrap_or_else(|| panic!("no Ritual"))
}

pub(super) fn results(app: &mut App) -> &mut Results {
    &mut ritual(app)
        .tab_mut()
        .unwrap_or_else(|| panic!("no tab"))
        .results
}

/// View position of the payload row whose payload is `p`.
fn pos_of(app: &mut App, p: &str) -> usize {
    let r = results(app);
    (0..r.shown())
        .find(|&i| {
            r.row(i)
                .is_some_and(|x| x.payloads.first().is_some_and(|y| y == p.as_bytes()))
        })
        .unwrap_or_else(|| panic!("no row {p}"))
}

/// Fires the built-in `bytes-00-ff` Quick Cast at `GET /?q=x` (the `x`)
/// against a fresh shop, confirms the out-of-scope question and waits for
/// the end, the Canary hits and the selected baseline's record.
async fn run_shop_cast(rig: &mut RealEngine, w: u16, h: u16) -> (App, Shop) {
    let canary = rig.engine.handle().canary_create("probe").unwrap();
    let shop = shop_origin(canary.id.as_str().to_owned()).await;
    let mut app = App::sized(w, h);
    app.attach(rig);
    let template = HttpMessage::request(b"GET /?q=x HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec());
    let at = template.as_bytes().iter().position(|b| *b == b'x').unwrap();
    let registry = hexe_core::cast::CastRegistry::builtin().unwrap();
    let cast = registry.get("bytes-00-ff").unwrap();
    let target = Target::new(Scheme::Http, "127.0.0.1", shop.addr.port());
    let config = cast
        .compile(target, &template, Span::new(at, at + 1))
        .unwrap();
    assert!(config.options.baseline, "a Quick Cast sends the baseline");
    app.request(AppRequest::RunCast {
        config: Box::new(config),
        name: cast.name().to_owned(),
    });
    app.wait_for_screen(rig, "Fire a Quick Cast out of scope?")
        .await;
    app.tick(1_100);
    app.keys("tab enter");
    app.wait_for_screen(rig, "256 of 256").await;
    app.wait_for_screen(rig, "Browse our catalogue").await;
    viewers_filled(&mut app, rig).await;
    // The Canary poll after the end (history is written in batches).
    for _ in 0..4 {
        app.tick(600);
    }
    (app, shop)
}

/// Waits until no result's record is on its way to the viewers.
async fn viewers_filled(app: &mut App, rig: &mut RealEngine) {
    for _ in 0..crate::testkit::engine::polls(25) {
        if ritual(app).tab().is_some_and(|t| t.loading.is_none()) {
            return;
        }
        app.pump(rig, Duration::from_millis(25)).await;
    }
    panic!("the selected result never loaded:\n{}", app.screen());
}

/// `assert_screen!` with the engine's random proxy port masked (the status
/// bar names the listener).
pub(super) fn snapshot(app: &App, name: &str) {
    let (w, h) = app.size();
    let screen = app.screen();
    let mut out = String::with_capacity(screen.len());
    let mut rest = screen.as_str();
    while let Some(at) = rest.find("127.0.0.1:") {
        let (head, tail) = rest.split_at(at + "127.0.0.1:".len());
        out.push_str(head);
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        out.push_str(&"#".repeat(digits));
        rest = tail.get(digits..).unwrap_or("");
    }
    out.push_str(rest);
    let out = mask_times(&out);
    insta::assert_snapshot!(format!("{name}_{w}x{h}"), out.trim_end_matches('\n'));
}

/// What follows the digits of a cast time on a response's bottom bar.
const TIME_TAIL: &str = " ms │ / find";

/// `text` with the real cast time of a response's bottom bar (`329 B ·
/// 1 ms │ / find`) masked as `# ms`, however many digits it has. In a styled
/// screen the runs listed under that row are moved to match, so a slow
/// machine (`12 ms`) gives the same snapshot as a fast one.
pub(crate) fn mask_times(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    // The time of the row above: its first cell and its spare digits.
    let mut above: Option<(usize, usize)> = None;
    for line in text.lines() {
        if let (Some((start, extra)), Some(runs)) = (above, line.strip_prefix("    · ")) {
            out.push(format!("    · {}", shift_runs(runs, start, extra)));
            above = None;
            continue;
        }
        let (masked, time) = mask_time(line);
        out.push(masked);
        above = time;
    }
    out.join("\n")
}

/// `line` with its cast time masked, and the character the time starts at
/// with the digits it had beyond one. Cells after the field stay in place; a
/// styled row, which ends at its last character, gets no blanks added.
fn mask_time(line: &str) -> (String, Option<(usize, usize)>) {
    let Some(at) = line.find(TIME_TAIL) else {
        return (line.to_owned(), None);
    };
    let head = &line[..at];
    let digits = head.bytes().rev().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return (line.to_owned(), None);
    }
    let head = &head[..head.len() - digits];
    let rest = &line[at + TIME_TAIL.len()..];
    let mut out = format!("{head}#{TIME_TAIL}");
    if !rest.is_empty() {
        out.push_str(&" ".repeat(digits - 1));
        out.push_str(rest);
    }
    (out, Some((head.chars().count(), digits - 1)))
}

/// The style runs `a-b style | …` with every edge inside the time field
/// moved `extra` cells to the left.
fn shift_runs(runs: &str, start: usize, extra: usize) -> String {
    let end = start + 1 + extra + TIME_TAIL.chars().count();
    let shift = |n: usize| if n > start && n <= end { n - extra } else { n };
    let moved = |run: &str| -> Option<String> {
        let (cells, style) = run.split_once(' ')?;
        let (a, b) = cells.split_once('-')?;
        let (a, b) = (shift(a.parse().ok()?), shift(b.parse().ok()?));
        Some(format!("{a}-{b} {style}"))
    };
    runs.split(" | ")
        .map(|run| moved(run).unwrap_or_else(|| run.to_owned()))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// A two or three digit time masks to the same text and the same style runs
/// as a one digit time (the 0.4.0 gate went red on a 10 ms cast).
#[test]
fn a_slow_cast_masks_to_the_same_snapshot_as_a_fast_one() {
    let screen = |time: &str, runs: &str| {
        format!(" 41 B │ / find  │ 337 B · {time} ms │ / find\n    · 1-5 m | {runs}")
    };
    let fast = &screen("1", "18-30 m | 31-32 border | 33-39 m");
    let slow = &screen("10", "18-31 m | 32-33 border | 34-40 m");
    let slower = &screen("120", "18-32 m | 33-34 border | 35-41 m");
    let want = mask_times(fast);
    assert!(want.contains("· # ms │ / find"), "{want}");
    assert_eq!(mask_times(slow), want);
    assert_eq!(mask_times(slower), want);
}

/// Stable times for snapshots: the slow row keeps its real lateness.
pub(super) fn retime(app: &mut App) {
    results(app).retime(|r| {
        Some(if r.payloads.first().is_some_and(|p| p == b"%44") {
            450
        } else {
            3
        })
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_byte_cast_shows_the_run_shape() {
    let mut rig = RealEngine::start().await;
    let (mut app, shop) = run_shop_cast(&mut rig, 120, 40).await;
    assert_eq!(
        shop.served.load(Ordering::SeqCst),
        257,
        "256 payloads and the baseline"
    );
    let r = results(&mut app);
    assert_eq!(r.requests(), 256);
    let base = r.row(0).cloned().unwrap();
    assert!(base.baseline && base.history_id.is_some());
    assert_eq!(base.diff.map(|d| d.class), Some(DiffClass::Baseline));
    let row_at = |app: &mut App, p: &str| {
        let pos = pos_of(app, p);
        let r = results(app);
        (
            r.row(pos).cloned().unwrap(),
            r.outlier_at(pos),
            r.canary_at(pos),
        )
    };
    let (flip, odd, _) = row_at(&mut app, "%41");
    assert_eq!(flip.status, Some(500));
    assert_eq!(flip.diff.map(|d| d.class), Some(DiffClass::Differs));
    assert!(odd.contains(OutlierFlags::STATUS));
    let (long, odd, _) = row_at(&mut app, "%42");
    assert_eq!(long.diff.map(|d| d.class), Some(DiffClass::Differs));
    assert!(odd.contains(OutlierFlags::LENGTH));
    assert!(long.metrics.unwrap().lines > base.metrics.unwrap().lines);
    let (echo, _, _) = row_at(&mut app, "%43");
    assert!(echo.reflected.encoded, "{:?}", echo.reflected);
    let (slow, _, _) = row_at(&mut app, "%44");
    assert!(slow.time_ms.unwrap() >= 450);
    let (_, _, canary) = row_at(&mut app, "%2D");
    assert!(canary, "the Canary token in its response");
    let (plain, _, canary) = row_at(&mut app, "%61");
    assert_eq!(plain.diff.map(|d| d.class), Some(DiffClass::Same));
    assert!(!canary && !plain.reflected.any());
    // Snapshots, with stable times and no toast.
    // The end led to the first outlier (U2): selected, in view.
    let first = (0..results(&mut app).shown())
        .find(|&p| !results(&mut app).outlier_at(p).is_empty())
        .unwrap();
    assert_eq!(results(&mut app).selected(), Some(first));
    // Stable times (a loaded machine adds time outliers), then the first
    // outlier again, by keys, so the snapshot does not depend on timing: its
    // record is still on its way, the viewers hold the baseline's.
    retime(&mut app);
    assert_eq!(row_at(&mut app, "%44").1, OutlierFlags::TIME);
    assert!(row_at(&mut app, "%61").1.is_empty());
    app.act(Action::ScrollTop);
    viewers_filled(&mut app, &mut rig).await;
    app.act(Action::Ritual(RitualCmd::OutlierNext));
    app.tick(30_000);
    let screen = app.screen();
    assert!(screen.contains("▸▌ 46 %2D"), "{screen}");
    assert!(screen.contains("✓ 256 of 256"), "{screen}");
    assert!(screen.contains("Odd"), "{screen}");
    snapshot(&app, "ritual_quick_cast_results");
    app.resize(80, 24);
    snapshot(&app, "ritual_quick_cast_results");
    app.wait_for_screen(&mut rig, "GET /?q=%2D HTTP/1.1").await;
    // The outliers filter, then a jump, at 80×24.
    app.act(Action::Ritual(RitualCmd::Filter(ResultFilter::Outliers)));
    app.act(Action::Ritual(RitualCmd::OutlierNext));
    let screen = app.screen();
    for want in ["%41", "%42", "%44", "▌", " of 256"] {
        assert!(screen.contains(want), "{want}: {screen}");
    }
    assert!(!screen.contains("%61"), "{screen}");
    viewers_filled(&mut app, &mut rig).await;
    snapshot(&app, "ritual_quick_cast_outliers");
    // Plain glyphs (`[ui] glyphs = "plain"`): the marks stay one cell each.
    app.plain_glyphs();
    let screen = app.screen();
    for want in ["! ", " # ", "*", "+/- B"] {
        assert!(screen.contains(want), "{want:?}: {screen}");
    }
    assert!(!screen.contains('◆') && !screen.contains('≠'), "{screen}");
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sort_by_diff_puts_the_differing_rows_first() {
    let mut rig = RealEngine::start().await;
    let (mut app, _shop) = run_shop_cast(&mut rig, 120, 40).await;
    retime(&mut app);
    app.act(Action::Ritual(RitualCmd::SortBy(ResultColumn::Diff)));
    // The end selected the first outlier (U2); the top of the sort here.
    app.act(Action::ScrollTop);
    let r = results(&mut app);
    assert!(r.row(0).is_some_and(|x| x.baseline), "pinned");
    let top: Vec<String> = (1..6)
        .filter_map(|p| r.row(p))
        .map(|x| String::from_utf8_lossy(&x.payloads[0]).into_owned())
        .collect();
    // The five answers that differ lead, the plain pages follow.
    for want in ["%41", "%42", "%43", "%2D"] {
        assert!(top.iter().any(|t| t == want), "{want} in {top:?}");
    }
    let next = r.row(6).and_then(|x| x.diff).map(|d| d.class);
    assert_eq!(next, Some(DiffClass::Same), "{top:?}");
    app.tick(30_000);
    viewers_filled(&mut app, &mut rig).await;
    let screen = app.screen();
    assert!(screen.contains("± B▼"), "{screen}");
    snapshot(&app, "ritual_quick_cast_by_diff");
    // QA-2421: the Status header keeps its name beside the arrow.
    app.act(Action::Ritual(RitualCmd::SortBy(ResultColumn::Status)));
    let screen = app.screen();
    assert!(
        screen.contains("Status▲") || screen.contains("Status▼"),
        "{screen}"
    );
    assert!(!screen.contains("Statu…"), "{screen}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QC3: Send to Recast on a row whose record was never loaded loads it and
/// opens that row's exact request (payload applied) in a preloaded Recast
/// tab; nothing is cast (the origin sees no new request).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_to_recast_before_the_row_ever_loaded() {
    let mut rig = RealEngine::start().await;
    let (mut app, shop) = run_shop_cast(&mut rig, 120, 40).await;
    let before = shop.served.load(Ordering::SeqCst);
    let pos = pos_of(&mut app, "%42");
    // Select without loading (as a sort or filter change can leave it).
    results(&mut app).select(pos, 10);
    let t = ritual(&mut app).tab().unwrap();
    let hid = t.results.selected_row().and_then(|r| r.history_id).unwrap();
    assert_ne!(t.shown, Some(hid), "not loaded yet");
    app.act(Action::SendToRecast);
    app.wait_for_screen(&mut rig, "Sent to Recast #1").await;
    // The Recast tab holds that row's exact request, not cast.
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    let screen = app.screen();
    assert!(screen.contains("GET /?q=%42 HTTP/1.1"), "{screen}");
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(
        shop.served.load(Ordering::SeqCst),
        before,
        "rule 9: never cast"
    );
    // A row with no stored exchange says so.
    app.act(Action::SelectTab(ToolId::Ritual.tab()));
    let mut lost = AttackResult::new(999);
    lost.payloads = vec![b"zz".to_vec()];
    lost.error = Some("refused".into());
    results(&mut app).push(lost);
    let pos = pos_of(&mut app, "zz");
    results(&mut app).select(pos, 10);
    app.act(Action::SendToRecast);
    assert_eq!(app.toast(), "No stored exchange for this row");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-RIT-1: down and straight up again, before the lower row's record was
/// read: its exchange came to stand beside the row selected again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_record_does_not_replace_the_selected_rows() {
    let mut rig = RealEngine::start().await;
    let (mut app, _shop) = run_shop_cast(&mut rig, 120, 40).await;
    app.act(Action::ScrollTop);
    viewers_filled(&mut app, &mut rig).await;
    let loads = |app: &mut App| {
        let t = ritual(app).tab().unwrap();
        (t.shown, t.loading.map(|(request, _)| request))
    };
    let (shown, none) = loads(&mut app);
    assert!(shown.is_some() && none.is_none(), "{}", app.screen());
    app.act(Action::ScrollDown);
    let (_, late) = loads(&mut app);
    let late = late.unwrap();
    app.act(Action::ScrollUp);
    let record = rig
        .wait_for(
            "the lower row's record",
            |n| matches!(n, EngineNotice::HistoryRecord { request, .. } if *request == late),
        )
        .await;
    app.notice(record);
    assert_eq!(loads(&mut app), (shown, None), "{}", app.screen());
    assert!(ritual(&mut app).shown_result(), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QC3: two marked rows open Scry with their labels; Compare with baseline
/// does it in one step.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn marks_and_compare_with_baseline_open_scry() {
    let mut rig = RealEngine::start().await;
    let (mut app, _shop) = run_shop_cast(&mut rig, 120, 40).await;
    let pos = pos_of(&mut app, "%41");
    results(&mut app).select(pos, 10);
    app.act(Action::Ritual(RitualCmd::Mark));
    assert_eq!(
        app.toast(),
        "Marked A · mark another for B · Ctrl+F12 compares with the selected row"
    );
    let pos = pos_of(&mut app, "%42");
    results(&mut app).select(pos, 10);
    app.act(Action::Ritual(RitualCmd::Mark));
    assert_eq!(results(&mut app).marked(), 2);
    retime(&mut app);
    viewers_filled(&mut app, &mut rig).await;
    app.tick(30_000);
    let screen = app.screen();
    assert!(screen.contains(" · 2 marked"), "{screen}");
    // The lens status line: the pane's own hints before `F8 mode`
    // (QA-2757).
    assert!(screen.contains("^F12 compare · m mark/unmark"), "{screen}");
    // The badges in the second lead cell (the first is the outlier `▌`).
    assert!(screen.contains("A 66 %41"), "{screen}");
    assert!(screen.contains("B 67 %42"), "{screen}");
    snapshot(&app, "ritual_quick_cast_marked");
    app.act(Action::ScryOverlay(crate::scry::ScryOverlayCmd::Compare));
    let labels = |app: &App| {
        let s = app
            .state
            .scry
            .as_deref()
            .unwrap_or_else(|| panic!("no Scry ({}): {}", app.toast(), app.screen()));
        (s.a.label.clone(), s.b.label.clone())
    };
    let (a, b) = labels(&app);
    assert!(a.starts_with("Ritual #1 · 66 %41"), "{a}");
    assert!(b.starts_with("Ritual #1 · 67 %42"), "{b}");
    app.wait_for_screen(&mut rig, "500").await;
    app.keys("esc");
    assert!(app.state.scry.is_none());
    // One step against the baseline, from the row menu's action.
    let pos = pos_of(&mut app, "%43");
    results(&mut app).select(pos, 10);
    app.act(Action::Ritual(RitualCmd::CompareBaseline));
    let (a, b) = labels(&app);
    assert!(a.starts_with("Ritual #1 · 0 baseline"), "{a}");
    assert!(b.starts_with("Ritual #1 · 68 %43"), "{b}");
    app.keys("esc");
    // The baseline cannot be compared with itself.
    results(&mut app).select(0, 10);
    app.act(Action::Ritual(RitualCmd::CompareBaseline));
    assert_eq!(app.toast(), "This is the baseline · select another result");
    // The row menu offers it all.
    let menu = ritual(&mut app)
        .context_menu(&MenuTarget::Keyboard)
        .unwrap();
    let actions = menu.actions();
    for want in [
        Action::SendToRecast,
        Action::Ritual(RitualCmd::CompareBaseline),
        Action::Ritual(RitualCmd::Mark),
        Action::ScryOverlay(crate::scry::ScryOverlayCmd::Compare),
    ] {
        assert!(actions.contains(&want), "{want:?} in {actions:?}");
    }
    // A new start prunes the marks.
    if let Some(t) = ritual(&mut app).tab_mut() {
        t.results.clear();
    }
    assert_eq!(results(&mut app).marked(), 0);
    rig.shutdown(Duration::from_secs(3)).await;
}
