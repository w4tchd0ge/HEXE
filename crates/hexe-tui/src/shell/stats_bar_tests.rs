//! The stats bar and the findings menu through the whole UI
//! (`docs/design/lens-shell-bench-statsbar.md` Part 2): the bar's row at
//! each width, its timer and redraw bound, its click targets and keys, and
//! the findings menu by key and by mouse.

use std::sync::Arc;

use hexe_core::findings::{Severity, Side};
use hexe_core::history::HistoryRecord;
use hexe_core::http::HttpMessage;
use hexe_core::matcher::TransactionId;
use hexe_core::net::Scheme;
use hexe_core::scanner::{EvidenceMark, IssueKey, IssueSource, IssueSummary};

use super::findings_menu::View;
use super::quick_menu::ShellCmd;
use super::stats_bar::{self, Part, TestFeed};
use crate::action::{Action, InterceptCmd};
use crate::app::Overlay;
use crate::hit::HitTarget;
use crate::testkit::{assert_screen, App};
use crate::tools::ToolId;

/// A lens-shell app at `w`x`h` with the bar's sampler running on `feed`.
fn bar_app(w: u16, h: u16, feed: &Arc<TestFeed>) -> App {
    let mut app = App::sized(w, h);
    app.lens();
    app.state.stats.feed = Some(feed.clone());
    // On the driver's clock, as an engine attach would be.
    app.tick(0);
    app.state.stats_arm();
    app.settle();
    app
}

fn feed() -> Arc<TestFeed> {
    Arc::new(TestFeed::default())
}

fn set_bytes(f: &TestFeed, up: u64, down: u64) {
    *f.bytes
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = (up, down);
}

fn set_ram(f: &TestFeed, bytes: Option<u64>) {
    *f.resident
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = bytes;
}

/// Row 0 of the screen.
fn row0(app: &App) -> String {
    app.screen().lines().next().unwrap_or_default().to_owned()
}

/// The plan's sketch state: intercept on, 3 held, 1.2 Mb/s over a ramp,
/// 182 MB, findings 4 (2 unseen when `unseen`), project `acme-shop`.
fn sketch(w: u16, unseen: bool) -> App {
    let f = feed();
    set_ram(&f, Some(182_000_000));
    let mut app = bar_app(w, 24, &f);
    app.state.proxy.intercept = true;
    app.state.proxy.pending = 3;
    app.state.project.name = "acme-shop".into();
    // A ramp of traffic, ending at 150 000 bytes a second (1.2 Mb/s).
    let mut total = 0u64;
    for step in [0u64, 20_000, 60_000, 150_000, 150_000, 150_000] {
        total += step;
        set_bytes(&f, total, 0);
        app.tick(1000);
    }
    app.state
        .stats
        .set_findings(4, if unseen { 2 } else { 0 }, 4);
    app.state.dirty = true;
    app.settle();
    app
}

#[test]
fn the_bar_at_200_120_80_and_60_columns() {
    let rows: Vec<(u16, String)> = [(200, false), (120, true), (80, false), (60, true)]
        .into_iter()
        .map(|(w, unseen)| (w, row0(&sketch(w, unseen))))
        .collect();
    for (w, row) in &rows {
        insta::assert_snapshot!(format!("stats_bar_row_{w}"), row.trim_end());
    }
    let r = |w: u16| {
        rows.iter()
            .find(|(x, _)| *x == w)
            .map(|(_, r)| r.trim_end().to_owned())
            .unwrap_or_default()
    };
    // F13: left intercept and held, mid the readings, right findings,
    // project and clock (F12: findings snaps right).
    assert!(
        r(200).starts_with(" intercept on │ held 3   "),
        "{}",
        r(200)
    );
    assert!(r(200).contains("1.2 Mb/s ⠤"), "{}", r(200));
    assert!(r(200).contains(" │ ram 182 MB "), "{}", r(200));
    assert!(
        r(200).ends_with("findings 4 │ ◆ acme-shop │ 14:00"),
        "{}",
        r(200)
    );
    assert!(
        r(120).ends_with("findings 4 · 2 new │ ◆ acme-shop │ 14:00"),
        "{}",
        r(120)
    );
    assert!(r(120).contains("1.2 Mb/s ⠤"), "{}", r(120));
    assert!(r(120).contains(" │ ram 182 MB "), "{}", r(120));
    assert!(r(80).ends_with("findings 4 │ ◆ acme-shop"), "{}", r(80));
    assert!(r(80).contains(" 1.2 Mb/s │ ram 182 MB "), "{}", r(80));
    assert!(
        !r(80).contains('⠤') && !r(80).contains("14:00"),
        "{}",
        r(80)
    );
    assert!(r(60).starts_with(" intercept on │ held 3 "), "{}", r(60));
    assert!(r(60).ends_with("findings 4 · 2 new"), "{}", r(60));
    assert!(r(60).contains(" 1.2 Mb/s "), "{}", r(60));
}

/// The right slot (findings, the project name, the clock) ends one cell
/// before the right edge at every width that shows them, with the left
/// slot still read from the left (F12).
#[test]
fn project_and_clock_sit_flush_right() {
    for (w, unseen, tail) in [
        (200, false, "findings 4 │ ◆ acme-shop │ 14:00 "),
        (160, true, "· 2 new │ ◆ acme-shop │ 14:00 "),
        (120, true, "· 2 new │ ◆ acme-shop │ 14:00 "),
        (80, false, "findings 4 │ ◆ acme-shop "),
    ] {
        let app = sketch(w, unseen);
        let row = row0(&app);
        assert_eq!(row.chars().count(), usize::from(w), "{row}");
        assert!(row.ends_with(tail), "{w}: {row:?}");
        assert!(row.starts_with(" intercept on │ held 3 "), "{w}: {row:?}");
    }
}

#[test]
fn segments_drop_in_the_stated_order() {
    let app = sketch(200, true);
    let bar = app.state.stats_bar_model();
    let theme = &app.state.theme;
    let at = |w| stats_bar::dropped_at(&bar, w, theme);
    assert_eq!(at(200), []);
    assert_eq!(at(120), [Part::RamSpark]);
    assert_eq!(at(81), [Part::RamSpark, Part::TrafficSpark, Part::Clock]);
    assert_eq!(
        at(80),
        [Part::RamSpark, Part::TrafficSpark, Part::Clock, Part::Ram]
    );
    // Narrowing a column at a time only ever drops the next part in order.
    let mut last = Vec::new();
    for w in (40..=200).rev() {
        let now = at(w);
        assert!(
            now.len() >= last.len() && now[..last.len()] == last[..],
            "{w}: {now:?}"
        );
        assert!(stats_bar::DROP_ORDER.starts_with(&now), "{w}: {now:?}");
        last = now;
    }
    assert_eq!(last.len(), stats_bar::DROP_ORDER.len());
    assert_eq!(
        at(60),
        [
            Part::RamSpark,
            Part::TrafficSpark,
            Part::Clock,
            Part::Ram,
            Part::Project
        ]
    );
    // Intercept, held, the traffic number and findings always stay: at
    // the floor with big numbers the findings note shortens instead.
    let mut big = bar.clone();
    big.held = 123;
    big.shown.tenths = 1234;
    big.shown.findings = 1234;
    big.shown.unseen = 999;
    let mut app60 = sketch(60, true);
    app60.state.proxy.pending = 123;
    app60.state.stats.shown = big.shown.clone();
    app60.state.dirty = true;
    app60.settle();
    let row = row0(&app60);
    assert!(row.starts_with(" intercept on │ held 123 "), "{row:?}");
    assert!(row.contains(" 123.4 Mb/s "), "{row:?}");
    assert!(row.trim_end().ends_with("findings 1234 +999"), "{row:?}");
}

#[test]
fn plain_glyphs_draw_no_sparklines() {
    let mut app = sketch(200, false);
    app.plain_glyphs();
    let r = row0(&app);
    assert!(
        r.contains("1.2 Mb/s | ram 182 MB   ")
            && r.trim_end().ends_with("findings 4 | @ acme-shop | 14:00"),
        "{r}"
    );
}

#[test]
fn one_sample_per_second_and_no_redraw_while_nothing_changes() {
    let f = feed();
    set_ram(&f, Some(100_000_000));
    let mut app = bar_app(120, 30, &f);
    let samples = |app: &App| app.state.stats.traffic().len();
    assert_eq!(samples(&app), 1, "one sample when the engine attached");
    app.tick(500);
    assert_eq!(samples(&app), 1, "not due yet");
    app.tick(500);
    assert_eq!(samples(&app), 2, "one per timer firing");
    // While the window fills, the RAM sparkline grows a cell every third
    // second: that is a change, drawn then.
    for i in 0..10 {
        app.tick(1000);
        assert_eq!(samples(&app), 3 + i, "one sample per second");
    }
    for _ in 0..stats_bar::RING {
        app.tick(1000);
    }
    assert_eq!(samples(&app), stats_bar::RING, "the window is full");
    // Ten idle seconds: a sample each, and nothing drawn.
    let before = app.draws();
    let due = app.state.stats.due;
    for _ in 0..10 {
        app.tick(1000);
    }
    assert_eq!(app.draws(), before, "an idle bar draws nothing");
    assert_eq!(
        app.state.stats.due,
        due.map(|d| d + 10 * stats_bar::SAMPLE_EVERY),
        "ten firings, ten samples"
    );
    // Traffic changes what the bar draws: one frame for that second.
    set_bytes(&f, 125_000, 0);
    app.tick(1000);
    assert_eq!(app.draws(), before + 1);
    assert!(row0(&app).contains("1.0 Mb/s"), "{}", row0(&app));
    // Over ten seconds of changing traffic, at most one frame a second.
    let before = app.draws();
    for i in 1..=10u64 {
        set_bytes(&f, 125_000 + i * 50_000 * i, 0);
        app.tick(1000);
    }
    assert!(
        app.draws() - before <= 10,
        "{} frames",
        app.draws() - before
    );
    // The deadline is a second away, never sooner.
    let due = app.state.next_deadline();
    assert_eq!(due, Some(app.now() + stats_bar::SAMPLE_EVERY));
}

#[test]
fn intercept_click_and_ctrl_t_toggle_and_held_opens_the_queue() {
    let f = feed();
    let mut app = bar_app(120, 30, &f);
    let (x, y) = app.find_text("intercept off");
    assert_eq!(y, 0);
    app.click(x + 2, y);
    assert!(app.state.proxy.intercept);
    assert!(row0(&app).starts_with(" intercept on │"), "{}", row0(&app));
    app.keys("ctrl+t");
    assert!(!app.state.proxy.intercept, "ctrl+t still toggles");
    assert!(row0(&app).starts_with(" intercept off │"));
    app.state.proxy.pending = 2;
    app.state.dirty = true;
    app.settle();
    let (x, y) = app.find_text("held 2");
    app.click(x + 1, y);
    assert!(
        app.state
            .applied
            .contains(&Action::Intercept(InterceptCmd::ShowIntercept)),
        "the held click opens the queue"
    );
    assert_eq!(app.active(), ToolId::Proxy);
}

#[test]
fn the_body_starts_under_the_bar_and_fits_at_60x16() {
    let f = feed();
    let app = bar_app(60, 16, &f);
    let screen = app.screen();
    let lines: Vec<&str> = screen.lines().collect();
    assert_eq!(lines.len(), 16);
    assert!(lines[0].starts_with(" intercept off │ held 0 "), "{screen}");
    assert!(lines[0].contains(" 0.0 Mb/s "), "{screen}");
    assert!(lines[0].contains("findings 0"), "{screen}");
    assert!(!screen.contains("too small"), "{screen}");
    assert_screen!(app, "stats_bar_floor");
}

fn key(check: &str, host: &str, passive: bool) -> IssueKey {
    IssueKey {
        check_id: check.into(),
        scheme: Scheme::Https,
        host: host.into(),
        port: 443,
        method: if passive { String::new() } else { "GET".into() },
        path_template: if passive {
            String::new()
        } else {
            "/search".into()
        },
        point: if passive {
            "passive".into()
        } else {
            "query:q".into()
        },
        variant: None,
    }
}

fn summary(seq: u64, title: &str, sev: Severity, passive: bool, txn: Option<i64>) -> IssueSummary {
    IssueSummary {
        seq,
        key: key(title, "shop.test", passive),
        severity: sev,
        source: if passive {
            IssueSource::Passive
        } else {
            IssueSource::Active
        },
        title: title.into(),
        location: if passive {
            "shop.test".into()
        } else {
            "shop.test/search".into()
        },
        insertion: (!passive).then(|| "query:q".into()),
        description: Some(format!("What {title} means and why it matters.")),
        occurrences: 1,
        evidence: txn.map(TransactionId),
        marks: txn
            .map(|_| {
                vec![EvidenceMark {
                    side: Side::Response,
                    range: 17..21,
                }]
            })
            .unwrap_or_default(),
        third_party: false,
    }
}

fn rows() -> Vec<IssueSummary> {
    vec![
        summary(6, "Reflected XSS in q", Severity::High, false, Some(11)),
        summary(
            5,
            "Session cookie without Secure",
            Severity::High,
            true,
            Some(12),
        ),
        summary(3, "SQL error on id", Severity::Medium, false, None),
        summary(
            2,
            "Server version disclosed",
            Severity::Info,
            true,
            Some(13),
        ),
    ]
}

fn menu(app: &App) -> &super::findings_menu::FindingsMenu {
    match &app.state.overlay {
        Some(Overlay::Findings(m)) => m,
        other => panic!("no findings menu: {other:?}\n{}", app.screen()),
    }
}

fn menu_mut(app: &mut App) -> &mut super::findings_menu::FindingsMenu {
    match &mut app.state.overlay {
        Some(Overlay::Findings(m)) => m,
        _ => panic!("no findings menu"),
    }
}

/// An app with the menu open on [`rows`] (4 findings, 2 unseen before it
/// opened).
fn open_menu(w: u16, h: u16) -> App {
    let f = feed();
    let mut app = bar_app(w, h, &f);
    app.state.stats.seen_seq = 4;
    app.state.stats.set_findings(4, 2, 6);
    app.state.dirty = true;
    app.settle();
    app.keys("alt+o");
    app.state.findings_menu_put_rows(rows());
    app.settle();
    app
}

fn evidence(id: i64) -> HistoryRecord {
    HistoryRecord {
        summary: crate::tools::logger::tests::row(id),
        request: HttpMessage::request(
            b"GET /search?q=%3Cx%3E HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec(),
        ),
        response: Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\n<x>".to_vec(),
        )),
        request_original: None,
    }
}

#[test]
fn unseen_findings_are_marked_until_the_menu_opens() {
    let f = feed();
    let mut app = bar_app(120, 30, &f);
    app.state.stats.seen_seq = 4;
    app.state.stats.set_findings(4, 2, 6);
    app.state.dirty = true;
    app.settle();
    assert!(row0(&app).contains("findings 4 · 2 new"), "{}", row0(&app));
    app.keys("alt+o");
    app.state.findings_menu_put_rows(rows());
    app.settle();
    assert!(row0(&app).contains("findings 4 │") || row0(&app).contains("findings 4 "));
    assert!(
        !row0(&app).contains("new"),
        "opening clears it: {}",
        row0(&app)
    );
    assert_eq!(app.state.stats.seen_seq, 6);
    let screen = app.screen();
    let line = |t: &str| {
        screen
            .lines()
            .find(|l| l.contains(t))
            .unwrap_or_default()
            .to_owned()
    };
    assert!(line("Reflected XSS").contains("•HIGH"), "{screen}");
    assert!(line("Session cookie").contains("•HIGH"), "{screen}");
    assert!(!line("SQL error").contains('•'), "{screen}");
    // Closed and opened again: nothing is new any more.
    app.keys("esc alt+o");
    app.state.findings_menu_put_rows(rows());
    app.settle();
    assert!(!app.screen().contains('•'), "{}", app.screen());
}

#[test]
fn the_menu_opens_and_closes_by_key_and_by_mouse() {
    let mut app = open_menu(120, 30);
    assert_eq!(app.chain(), [crate::keymap::Context::FindingsMenu]);
    let (_, y) = app.find_text("Reflected XSS in q");
    assert!(y >= 2, "under the bar");
    app.keys("esc");
    assert!(app.state.overlay.is_none(), "esc closes");
    // The segment's click opens it; alt+o again closes it.
    let (x, y) = app.find_text("findings 4");
    assert_eq!(y, 0);
    app.click(x + 1, y);
    assert!(matches!(app.state.overlay, Some(Overlay::Findings(_))));
    app.keys("alt+o");
    assert!(app.state.overlay.is_none(), "the key toggles it");
    // A click outside closes it.
    app.keys("alt+o");
    app.state.findings_menu_put_rows(rows());
    app.settle();
    app.click(100, 25);
    assert!(app.state.overlay.is_none(), "a click outside closes");
    // The palette lists it by this title.
    let title = Action::Shell(ShellCmd::FindingsMenu).title();
    assert_eq!(title, "Open the findings menu");
}

#[test]
fn the_filter_cycles_by_key_and_is_picked_by_click() {
    let mut app = open_menu(120, 30);
    assert_eq!(menu(&app).filter, IssueSource::All);
    app.keys("f");
    assert_eq!(menu(&app).filter, IssueSource::Active);
    app.keys("f");
    assert_eq!(menu(&app).filter, IssueSource::Passive);
    app.keys("f");
    assert_eq!(menu(&app).filter, IssueSource::All);
    let (x, y) = app.find(|t| *t == HitTarget::MenuRow { level: 1, row: 2 });
    app.click(x, y);
    assert_eq!(menu(&app).filter, IssueSource::Passive);
    assert!(app.screen().contains("No passive findings yet") || !menu(&app).loaded);
}

#[test]
fn enter_opens_the_detail_and_esc_returns_to_the_list() {
    let mut app = open_menu(120, 40);
    menu_mut(&mut app).evidence.put(evidence(11));
    app.state.dirty = true;
    app.settle();
    app.keys("enter");
    assert_eq!(menu(&app).view, View::Detail);
    let screen = app.screen();
    assert!(screen.contains("What Reflected XSS in q means"), "{screen}");
    assert!(screen.contains("insertion point query:q"), "{screen}");
    assert!(
        screen.contains("GET /search?q=%3Cx%3E HTTP/1.1"),
        "{screen}"
    );
    assert!(screen.contains("HTTP/1.1 200 OK"), "{screen}");
    app.keys("esc");
    assert_eq!(menu(&app).view, View::List);
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    // A click on a row opens its detail.
    app.keys("alt+o");
    app.state.findings_menu_put_rows(rows());
    app.settle();
    let (x, y) = app.find_text("SQL error on id");
    app.click(x, y);
    assert_eq!(menu(&app).view, View::Detail);
    assert_eq!(menu(&app).selected, 2);
    assert!(
        app.screen().contains("No evidence exchange"),
        "{}",
        app.screen()
    );
}

#[test]
fn send_to_recast_creates_one_item_and_sends_nothing() {
    let mut app = open_menu(120, 30);
    assert_eq!(app.state.bench().first(), Some(&(ToolId::Recast, 0)));
    // Still loading: a toast, nothing created.
    app.keys("ctrl+r");
    assert!(
        app.toast().contains("still loading") || app.toast().contains("no longer"),
        "{}",
        app.toast()
    );
    assert_eq!(app.state.bench().first(), Some(&(ToolId::Recast, 0)));
    assert!(matches!(app.state.overlay, Some(Overlay::Findings(_))));
    menu_mut(&mut app).evidence.put(evidence(11));
    app.keys("ctrl+r");
    assert!(app.state.overlay.is_none(), "the menu closed");
    assert_eq!(
        app.state.bench().first(),
        Some(&(ToolId::Recast, 1)),
        "one item"
    );
    // Like the Scanner's own send: the item waits in Recast, the view
    // stays where it was.
    assert_eq!(app.active(), ToolId::Proxy);
    assert!(
        !app.state
            .applied
            .iter()
            .any(|a| matches!(a, Action::CastRequest)),
        "nothing was cast"
    );
}

/// SR8.a: a leak's evidence is a request to a host out of scope. The menu
/// does not say it can go to Recast, and the key refuses with the reason.
#[test]
fn a_third_partys_request_stays_out_of_recast() {
    let open = |third_party: bool| {
        let mut app = open_menu(120, 40);
        let title = "Referer leaked to cdn.other.test: api_key";
        let mut leak = summary(7, title, Severity::Low, true, Some(11));
        leak.third_party = third_party;
        app.state.findings_menu_put_rows(vec![leak]);
        menu_mut(&mut app).evidence.put(evidence(11));
        app.state.dirty = true;
        app.settle();
        app
    };
    let offered = |app: &App| app.screen().contains("to Recast");

    let mut app = open(true);
    // The same row, had its request gone to a host in scope.
    let mut other = open(false);
    for view in [View::List, View::Detail] {
        if view == View::Detail {
            app.keys("enter");
            other.keys("enter");
        }
        assert_eq!((menu(&app).view, menu(&other).view), (view, view));
        assert!(offered(&other), "{view:?} hides it:\n{}", other.screen());
        assert!(!offered(&app), "{view:?} offers it:\n{}", app.screen());
        app.state.toast = None;
        app.keys("ctrl+r");
        assert_eq!(app.toast(), crate::tools::scanner::THIRD_PARTY_NOT_SENT);
        assert_eq!(app.state.bench().first(), Some(&(ToolId::Recast, 0)));
        assert!(matches!(app.state.overlay, Some(Overlay::Findings(_))));
    }
}

#[test]
fn the_empty_menu_says_how_to_start() {
    let f = feed();
    let mut app = bar_app(120, 30, &f);
    app.keys("alt+o");
    let screen = app.screen();
    assert!(screen.contains("No findings yet"), "{screen}");
    assert!(
        screen.contains("Passive checks read proxied traffic in scope"),
        "{screen}"
    );
    assert!(screen.contains("F9 on a request"), "{screen}");
}

#[test]
fn snapshots_of_the_menu() {
    for (w, h) in [(80, 24), (120, 40), (200, 60)] {
        let app = open_menu(w, h);
        assert_screen!(app, "findings_menu_list");
        let mut app = open_menu(w, h);
        menu_mut(&mut app).evidence.put(evidence(11));
        app.keys("enter");
        assert_screen!(app, "findings_menu_detail");
        let f = feed();
        let mut app = bar_app(w, h, &f);
        app.keys("alt+o");
        assert_screen!(app, "findings_menu_empty");
    }
}

/// The count follows the scanner: a passive and an active issue notice
/// move it at once, from the real engine's book.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_count_follows_passive_and_active_notices() {
    use std::time::Duration;
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = App::sized(120, 30);
    app.lens();
    app.attach(&rig);
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert!(row0(&app).contains("findings 0"), "{}", row0(&app));
    let issue = |name: &str| hexe_core::scanner::Issue {
        check_id: name.into(),
        name: name.into(),
        severity: Severity::Low,
        tags: Vec::new(),
        confidence: 0.9,
        insertion: hexe_core::insertion::Context::Plugin("passive.exchange".into()),
        payload: hexe_core::matcher::PayloadView::verbatim(Vec::new()),
        hit: hexe_core::matcher::HitRecord::empty(hexe_core::matcher::MatcherId::new("m"), 0.9),
        origin_ref: "o".into(),
        info: Arc::new(hexe_core::scanner::CheckInfo::default()),
        oast: Vec::new(),
    };
    let view = crate::engine::issue_view;
    // A passive issue.
    let i = issue("passive-one");
    handle.scan_issue_record_for_test(key("passive-one", "a.test", true), &i);
    app.notice(crate::engine::EngineNotice::PassiveIssue {
        target: hexe_core::net::Target::new(Scheme::Https, "a.test", 443),
        issue: Box::new(view(&i)),
        new: true,
        count: 1,
    });
    assert!(row0(&app).contains("findings 1 · 1 new"), "{}", row0(&app));
    // An active one.
    let i = issue("active-one");
    handle.scan_issue_record_for_test(key("active-one", "a.test", false), &i);
    app.notice(crate::engine::EngineNotice::Scan {
        scan: 1,
        update: crate::engine::ScanUpdate::Issue(Box::new(view(&i))),
    });
    assert!(row0(&app).contains("findings 2 · 2 new"), "{}", row0(&app));
    // The menu lists both from the engine, ranked off the UI thread.
    app.keys("alt+o");
    app.wait_for_screen(&mut rig, "passive-one").await;
    app.wait_for_screen(&mut rig, "active-one").await;
    assert!(
        row0(&app).contains("findings 2 ") && !row0(&app).contains("new"),
        "{}",
        row0(&app)
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Playtest A3 "everywhere": a findings menu with more rows than fit draws
/// a bar on its frame; a drag shows the last rows and brings the selection
/// along, and the release opens nothing.
#[test]
fn a_long_findings_menu_has_a_bar_that_drags() {
    let mut app = open_menu(80, 24);
    let many: Vec<IssueSummary> = (0..40)
        .map(|n| {
            summary(
                100 - n,
                &format!("Finding number {n}"),
                Severity::Low,
                n % 2 == 0,
                None,
            )
        })
        .collect();
    app.state.findings_menu_put_rows(many);
    app.settle();
    let bar = |app: &App| {
        app.hits()
            .regions()
            .iter()
            .rev()
            .find_map(|(r, t)| match t {
                HitTarget::ScrollBar(b) => Some((*r, **b)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no bar:\n{}", app.screen()))
    };
    let (track, b) = bar(&app);
    assert_eq!((b.total, b.offset), (40, 0));
    insta::assert_snapshot!("a3_findings_menu_bar_80x24", app.screen());
    let t = crate::ui::kit::scrollbar::thumb(track.height, b.total, b.view, b.offset)
        .unwrap_or_else(|| panic!("no thumb"));
    app.drag((track.x, track.y + t.pos), (track.x, 23));
    let (_, end) = bar(&app);
    assert_eq!(end.offset + end.view, end.total, "the last page");
    let m = menu(&app);
    assert!(m.selected >= m.top, "the selection came along");
    assert_eq!(
        m.view,
        crate::shell::findings_menu::View::List,
        "nothing opened"
    );
}

/// MR: while proxy rules are on the bar says so in `warn` (`M&R n`); a
/// click opens the rules; the shell tree offers the same action.
#[test]
fn the_match_and_replace_chip_shows_while_rules_are_on() {
    let f = feed();
    let mut app = bar_app(120, 30, &f);
    assert!(!row0(&app).contains("M&R"), "{}", row0(&app));
    app.state.stats.shown.rules = 2;
    app.state.dirty = true;
    app.settle();
    assert!(row0(&app).contains("M&R 2"), "{}", row0(&app));
    let open = Action::Rules(crate::action::RulesCmd::Open);
    let (x, y) = app.find(|t| matches!(t, HitTarget::Button(a) if **a == open));
    assert_eq!(y, 0);
    let Some(view) = app.state.window_view() else {
        panic!("a window view")
    };
    let offered = view.tree().preorder().any(|n| {
        n.actions
            .iter()
            .any(|a| view.resolve(n.id, a.name.as_str()) == Some(&open))
    });
    assert!(offered, "the chip's click is a node action");
    app.click(x, y);
    assert_eq!(app.active(), ToolId::Settings);
}

/// MR review: project rules that are on but wait for consent show in the
/// chip even when no rule runs, so the tester knows the project wants to
/// alter traffic.
#[test]
fn the_chip_says_when_project_rules_wait_for_consent() {
    let f = feed();
    let mut app = bar_app(120, 30, &f);
    app.state.stats.shown.rules_waiting = 2;
    app.state.dirty = true;
    app.settle();
    assert!(row0(&app).contains("M&R 0 · 2 waiting"), "{}", row0(&app));
    app.state.stats.shown.rules = 1;
    app.state.dirty = true;
    app.settle();
    assert!(row0(&app).contains("M&R 1 · 2 waiting"), "{}", row0(&app));
}

/// BX-E: while user extensions are loaded in HEXE's browser the bar says
/// so in `warn` (`ext n`); a click opens the list under Settings › Browser;
/// the shell tree offers the same action.
#[test]
fn the_extension_chip_shows_while_user_extensions_are_loaded() {
    let f = feed();
    let mut app = bar_app(120, 30, &f);
    assert!(!row0(&app).contains("ext "), "{}", row0(&app));
    app.state.stats.shown.ext = 2;
    app.state.dirty = true;
    app.settle();
    assert!(row0(&app).contains("ext 2"), "{}", row0(&app));
    let open = Action::BrowserExt(crate::action::BrowserExtCmd::Open);
    let (x, y) = app.find(|t| matches!(t, HitTarget::Button(a) if **a == open));
    assert_eq!(y, 0);
    let Some(view) = app.state.window_view() else {
        panic!("a window view")
    };
    let offered = view.tree().preorder().any(|n| {
        n.actions
            .iter()
            .any(|a| view.resolve(n.id, a.name.as_str()) == Some(&open))
    });
    assert!(offered, "the chip's click is a node action");
    app.click(x, y);
    assert_eq!(app.active(), ToolId::Settings);
}
