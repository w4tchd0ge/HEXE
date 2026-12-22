//! SC2 review round (plan §19), engine side, tests written first by QA:
//! V1 hostile server text never reaches a `ScanIssueView` raw or unbounded,
//! V2 an unchanged user passive check is not re-swept at start and no row is
//! counted twice across a restart or an off→on switch, V3 issues booked
//! before the stored book finished loading survive the load, V4 repeats of
//! one key do not flood the UI with one notice each.

use std::sync::Arc;
use std::time::Duration;

use hexe_core::findings::Severity;
use hexe_core::history::{HistoryId, NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::plugin::{
    FindingSide, ObservedExchange, PassiveCheck, PluginContext, PluginFinding, PluginRegistry,
    SurfaceMeta,
};
use hexe_core::scanner::{IssueBook, IssueKey, PassiveExchange, PassiveRunner};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};

use super::notice::{self, EngineNotice, PassiveSweepUpdate};
use super::scanner::issue_view;
use super::{Engine, EngineOptions, PassiveConfig};
use crate::testkit::engine::WAIT;
use crate::testkit::RealEngine;

// ---------------------------------------------------------------------------
// V1: hostile server text
// ---------------------------------------------------------------------------

/// QA bound on a passive issue's title (plan §19 V1 leaves the exact cut to
/// the implementer; a title is one table cell).
const MAX_TITLE_CHARS: usize = 200;
/// QA bound on its detail.
const MAX_DETAIL_CHARS: usize = 2_000;

/// A character that must never reach the screen raw: controls (ESC, BEL,
/// C1), bidi overrides/isolates/marks, zero-width and line/paragraph
/// separators.
fn hostile(c: char) -> bool {
    c.is_control()
        || ('\u{200b}'..='\u{200f}').contains(&c)
        || ('\u{2028}'..='\u{202e}').contains(&c)
        || ('\u{2060}'..='\u{2069}').contains(&c)
        || c == '\u{061c}'
        || c == '\u{feff}'
}

/// Every text field of `view` a server can steer: escaped and bounded.
fn assert_clean(what: &str, view: &super::ScanIssueView) {
    let fields = [
        ("name", view.name.as_str(), MAX_TITLE_CHARS),
        (
            "finding title",
            view.finding.title.as_str(),
            MAX_TITLE_CHARS,
        ),
        (
            "finding description",
            view.finding.description.as_str(),
            MAX_DETAIL_CHARS,
        ),
    ];
    for (field, text, max) in fields {
        if let Some(c) = text.chars().find(|c| hostile(*c)) {
            panic!(
                "escape: {what}: {field} carries raw U+{:04X}: {:?}",
                u32::from(c),
                text.chars().take(120).collect::<String>()
            );
        }
        let n = text.chars().count();
        assert!(
            n <= max,
            "cut: {what}: {field} is {n} characters (bound {max}): {:?}…",
            text.chars().take(80).collect::<String>()
        );
    }
}

/// The hostile payload: an ANSI clear-screen, a BEL, a C1 CSI, a bidi
/// override (filename spoof), a zero-width space and an isolate.
const NASTY: &str = "\u{1b}[2J\u{07}\u{9b}31m\u{202e}fdp.exe\u{200b}\u{2066}x";

fn shop() -> Target {
    Target::new(Scheme::Https, "shop.test", 443)
}

fn shop_scope() -> SharedScope {
    SharedScope::new(Scope::new().include(ScopeRule::host("shop.test").expect("rule")))
}

fn views(runner: &PassiveRunner, request: &[u8], response: &[u8]) -> Vec<super::ScanIssueView> {
    let source = ToolSource::Proxy;
    let target = shop();
    runner
        .inspect(&PassiveExchange {
            id: HistoryId(1),
            source: &source,
            target: &target,
            request,
            response: Some(response),
        })
        .iter()
        .map(issue_view)
        .collect()
}

fn page(head: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nStrict-Transport-Security: max-age=31536000\r\n\
         X-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'self'\r\n{head}Content-Length: 2\r\n\r\nok"
    )
    .into_bytes()
}

/// §19 V1: a cookie name (bidi, zero-width, controls) and a 60 KiB cookie
/// name reach the cookie-flags title escaped and cut.
#[test]
fn hostile_cookie_names_reach_the_issue_view_escaped_and_cut() {
    let runner = PassiveRunner::builtin()
        .expect("built-ins")
        .with_scope(shop_scope());
    let long = format!("session{}", "A".repeat(60 * 1024));
    let head = format!(
        "Set-Cookie: session{NASTY}=0f3a9c2e7b1d4f6a8c0e2b4d6f8a1c3e; Path=/\r\n\
         Set-Cookie: {long}=9e8d7c6b5a4f3e2d1c0b9a8f7e6d5c4b; Path=/\r\n"
    );
    let all = views(
        &runner,
        b"GET / HTTP/1.1\r\nHost: shop.test\r\n\r\n",
        &page(&head),
    );
    let cookies: Vec<_> = all
        .iter()
        .filter(|v| v.check_id == "cookie-flags")
        .collect();
    assert!(
        cookies.len() >= 2,
        "HARNESS ERROR: the two hostile cookies did not fire cookie-flags ({:?})",
        all.iter().map(|v| &v.check_id).collect::<Vec<_>>()
    );
    for v in cookies {
        assert_clean("cookie-flags", v);
    }
}

fn b64url(json: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json.as_bytes())
}

/// §19 V1: a JWT issuer is server text too.
#[test]
fn a_hostile_jwt_issuer_reaches_the_issue_view_escaped() {
    let runner = PassiveRunner::builtin()
        .expect("built-ins")
        .with_scope(shop_scope());
    let claims = serde_json::json!({ "iss": format!("auth{NASTY}"), "sub": "1" }).to_string();
    let token = format!(
        "{}.{}.",
        b64url(r#"{"alg":"none","typ":"JWT"}"#),
        b64url(&claims)
    );
    let all = views(
        &runner,
        format!("GET /api/me HTTP/1.1\r\nHost: shop.test\r\nAuthorization: Bearer {token}\r\n\r\n")
            .as_bytes(),
        &page(""),
    );
    let jwt: Vec<_> = all
        .iter()
        .filter(|v| v.check_id.starts_with("jwt"))
        .collect();
    assert!(
        !jwt.is_empty(),
        "HARNESS ERROR: the unsigned JWT did not fire ({:?})",
        all.iter().map(|v| &v.check_id).collect::<Vec<_>>()
    );
    for v in jwt {
        assert_clean("jwt", v);
    }
}

/// A plugin passive check that echoes a response header into its finding
/// (what a careless third-party check does).
struct Echo(SurfaceMeta);

impl PassiveCheck for Echo {
    fn meta(&self) -> &SurfaceMeta {
        &self.0
    }

    fn inspect(&self, exchange: &ObservedExchange<'_>, _cx: &PluginContext) -> Vec<PluginFinding> {
        let Some(resp) = exchange.response else {
            return Vec::new();
        };
        resp.headers_named("x-echo")
            .map(|h| {
                let text = String::from_utf8_lossy(resp.span_bytes(h.value)).into_owned();
                PluginFinding {
                    title: format!("Echo {text}"),
                    severity: Severity::Info,
                    detail: format!("The server said {text}"),
                    side: FindingSide::Response,
                    span: None,
                }
            })
            .collect()
    }
}

/// §19 V1: a plugin's title/detail built from server text goes through the
/// same escape model and cut.
#[test]
fn a_plugin_title_from_server_text_reaches_the_issue_view_escaped_and_cut() {
    let plugins = PluginRegistry::new();
    let _reg = plugins
        .register_passive_check(
            "qa.echo",
            Arc::new(Echo(SurfaceMeta::current("qa.echo.passive", "Echo"))),
        )
        .expect("register");
    let runner = PassiveRunner::new()
        .with_plugins(plugins)
        .with_scope(shop_scope());
    let head = format!("X-Echo: {NASTY}\r\nX-Echo: {}\r\n", "B".repeat(60 * 1024));
    let all = views(
        &runner,
        b"GET / HTTP/1.1\r\nHost: shop.test\r\n\r\n",
        &page(&head),
    );
    assert!(
        all.len() >= 2,
        "HARNESS ERROR: the echo plugin booked {} issues",
        all.len()
    );
    for v in &all {
        assert_clean("plugin", v);
    }
}

// ---------------------------------------------------------------------------
// V2: restart and re-sweep
// ---------------------------------------------------------------------------

const USER_CHECK: &str = r#"
[check]
id = "qa-user-marker"
name = "QA user marker"
kind = "passive"
severity = "info"

[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ['qa-marker-7f3e']
"#;

const MARKED: &str =
    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 14\r\n\r\nqa-marker-7f3e";

fn row(path: &str) -> NewEntry {
    NewEntry::new(
        ToolSource::Proxy,
        shop(),
        HttpMessage::request(
            format!("GET {path} HTTP/1.1\r\nHost: shop.test\r\n\r\n").into_bytes(),
        ),
        Some(HttpMessage::response(MARKED.as_bytes().to_vec())),
    )
}

fn opts(dir: &std::path::Path, checks: &std::path::Path) -> EngineOptions {
    let mut o = RealEngine::options(dir);
    o.checks_dir = Some(checks.to_path_buf());
    o
}

async fn start(dir: tempfile::TempDir, checks: &std::path::Path) -> RealEngine {
    let (tx, rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let engine = Engine::start_bounded(opts(dir.path(), checks), tx, PassiveConfig::default())
        .await
        .expect("engine start");
    engine
        .handle()
        .scope()
        .set(Scope::new().include(ScopeRule::host("shop.test").expect("rule")));
    let deadline = tokio::time::Instant::now() + WAIT;
    while !engine
        .handle()
        .scanner_registry()
        .all()
        .iter()
        .any(|c| c.id() == "qa-user-marker")
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "HARNESS ERROR: the user check never loaded"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    RealEngine {
        engine,
        rx,
        dir,
        seen: Vec::new(),
    }
}

fn marker_counts(rig: &RealEngine) -> Vec<usize> {
    rig.engine
        .handle()
        .scan_issue_book()
        .entries()
        .iter()
        .filter(|e| e.key.check_id == "qa-user-marker")
        .map(|e| e.occurrences)
        .collect()
}

/// Lower-case hex of `b`, the format the book stores swept digests in
/// (`IssueBook::set_swept`) and `PassiveSlot::unswept` compares against.
fn hex_lower(b: &[u8]) -> String {
    use std::fmt::Write as _;
    b.iter()
        .fold(String::with_capacity(b.len() * 2), |mut s, x| {
            let _ = write!(s, "{x:02x}");
            s
        })
}

/// §19 V2: the book remembers the fingerprint each user passive check was
/// last swept with; a restart with the same check does not sweep the
/// history again, and its counts stay put. Then an off→on switch on the
/// reloaded book counts no row twice.
///
/// Every wait here is on an event, not on a fixed window: the start sweep
/// runs on its own task gated on the stored book's load, so under load it
/// can finish arbitrarily late, and a sleep-based wait let the insert (or
/// the restart) race it — the swept digest then reached `issues.jsonl`
/// after the restarted engine had already read it, and the unchanged check
/// was re-swept.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unchanged_user_check_is_not_reswept_at_start_and_counts_survive() {
    let checks = tempfile::tempdir().expect("checks dir");
    std::fs::write(checks.path().join("qa-user-marker.toml"), USER_CHECK).expect("write check");
    let dir = tempfile::tempdir().expect("data dir");
    let mut rig = start(dir, checks.path()).await;
    // The first start sweeps the (empty) history with the new check. Wait
    // for that sweep's `Done`: when it is seen, `set_swept` has already
    // run and the book is marked dirty (run_sweep sets the digest before
    // delivering `Done`), so the runner also already carries the check.
    rig.wait_for("first start sweep done", |n| {
        matches!(
            n,
            EngineNotice::PassiveSweep {
                update: PassiveSweepUpdate::Done { .. },
                ..
            }
        )
    })
    .await;
    rig.engine
        .handle()
        .history()
        .expect("history")
        .insert((1..=5).map(|i| row(&format!("/{i}/"))).collect())
        .await
        .expect("insert");
    rig.engine.handle().passive_drain().await;
    assert_eq!(marker_counts(&rig), vec![5], "HARNESS ERROR: live booking");
    // No sleep before the restart: with the sweep done and the rows
    // drained, the book is dirty, and shutdown's `scan_tasks.close()`
    // writes it before `shutdown` returns.

    let RealEngine { engine, dir, .. } = rig;
    engine.shutdown(Duration::from_secs(3)).await;
    let mut rig = start(dir, checks.path()).await;
    // The load tells the UI the stored passive rows once (QA-2621); that
    // notice proves `issues.jsonl` was read from disk, so the book below
    // is the reloaded one, not a live booking.
    rig.wait_for("stored book loaded", |n| {
        matches!(
            n,
            EngineNotice::PassiveIssue { issue, new: false, .. }
                if issue.check_id == "qa-user-marker"
        )
    })
    .await;
    assert_eq!(
        marker_counts(&rig),
        vec![5],
        "restart: the reloaded book does not count the same 5 rows (×N after a restart)"
    );
    // The no-resweep precondition, asserted positively instead of by
    // counting notices in a time window: the reloaded book carries the
    // digest the check was last swept with, equal to the check as loaded
    // now — exactly the comparison `unswept` makes, so no start sweep can
    // start whenever the loader task runs.
    let book = rig.engine.handle().scan_issue_book();
    let expected_hex = {
        let registry = rig.engine.handle().scanner_registry();
        let check = registry
            .all()
            .iter()
            .find(|c| c.id() == "qa-user-marker")
            .expect("user check loaded");
        hex_lower(&check.source_digest())
    };
    assert_eq!(
        book.swept_digest("qa-user-marker"),
        Some(expected_hex.as_str()),
        "restart: the swept digest did not survive; the start would re-sweep the history"
    );

    rig.engine.handle().configure_passive(false, Vec::new());
    rig.engine.handle().configure_passive(true, Vec::new());
    rig.wait_for("off→on sweep done", |n| {
        matches!(
            n,
            EngineNotice::PassiveSweep {
                update: PassiveSweepUpdate::Done { .. },
                ..
            }
        )
    })
    .await;
    // With the digest in the book the off→on sweep is the only sweep that
    // can exist, so it is the one `Done` seen; any earlier `Done` in
    // `seen` means the unchanged check was re-swept at start.
    let dones = rig
        .seen
        .iter()
        .filter(|n| {
            matches!(
                n,
                EngineNotice::PassiveSweep {
                    update: PassiveSweepUpdate::Done { .. },
                    ..
                }
            )
        })
        .count();
    assert_eq!(
        dones, 1,
        "restart: an unchanged user passive check swept the whole history again at start ({dones} sweep Done notices up to the off→on sweep)"
    );
    assert_eq!(
        marker_counts(&rig),
        vec![5],
        "restart + off→on: rows counted before the restart were counted again"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---------------------------------------------------------------------------
// V3: the load race
// ---------------------------------------------------------------------------

fn dummy(check: &str, conf: f64, sev: Severity, txn: i64) -> hexe_core::scanner::Issue {
    use hexe_core::matcher::{HitRecord, MatcherId, PayloadView, TransactionId};
    let mut hit = HitRecord::empty(MatcherId::new("passive"), conf);
    hit.touch_txn(TransactionId(txn));
    hexe_core::scanner::Issue {
        check_id: check.into(),
        name: check.into(),
        severity: sev,
        tags: Vec::new(),
        confidence: conf,
        insertion: hexe_core::insertion::Context::Plugin("passive.exchange".into()),
        payload: PayloadView::verbatim(Vec::new()),
        hit,
        origin_ref: format!("passive/{check}"),
        info: Arc::new(hexe_core::scanner::CheckInfo::default()),
        oast: Vec::new(),
    }
}

fn host_key(check: &str, host: &str) -> IssueKey {
    IssueKey::passive(check, &Target::new(Scheme::Https, host, 443), None, None)
}

/// §19 V3: the passive runner starts booking before the stored book is
/// read. Whatever it booked must survive the load, merged with the stored
/// entries (same key: occurrences added, the stronger severity kept).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn issues_booked_before_the_book_loads_are_merged_not_replaced() {
    let dir = tempfile::tempdir().expect("dir");
    let tasks = dir.path().join("scanner").join("tasks.json");
    std::fs::create_dir_all(tasks.parent().expect("parent")).expect("mkdir");
    // On disk: key A seen on rows 1..=3.
    let mut stored = IssueBook::new();
    for row in 1..=3 {
        stored.record_row(
            host_key("version-banner", "a.shop.test"),
            &dummy("version-banner", 0.9, Severity::Info, row),
            row,
        );
    }
    std::fs::write(tasks.with_file_name("issues.jsonl"), stored.to_jsonl()).expect("write");

    let slot = super::scanner::TaskSlot::new(Some(tasks));
    {
        // Booked live before the load: A again (a new row, a higher
        // severity) and a new key B.
        let shared = slot.issues_shared();
        let mut book = shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        book.record_row(
            host_key("version-banner", "a.shop.test"),
            &dummy("version-banner", 0.9, Severity::Low, 10),
            10,
        );
        book.record_row(
            host_key("hsts-missing", "b.shop.test"),
            &dummy("hsts-missing", 1.0, Severity::Low, 11),
            11,
        );
    }
    let (tx, _rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    slot.clone().load(tx).await;
    let book = slot.issue_book();
    let a = book.get(&host_key("version-banner", "a.shop.test"));
    let b = book.get(&host_key("hsts-missing", "b.shop.test"));
    assert!(
        b.is_some(),
        "load race: an issue booked before the load was dropped by it ({:?})",
        book.entries()
            .iter()
            .map(|e| &e.key.check_id)
            .collect::<Vec<_>>()
    );
    let a = a.unwrap_or_else(|| panic!("load race: the stored entry is gone"));
    assert_eq!(
        a.occurrences, 4,
        "load race: the stored ×3 and the live ×1 of one key were not merged"
    );
    assert_eq!(
        a.issue.severity,
        Severity::Low,
        "load race: the merged entry lost the stronger severity"
    );
}

// ---------------------------------------------------------------------------
// V4: notice flood
// ---------------------------------------------------------------------------

const BANNER: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nServer: Apache/2.4.57 (Unix)\r\nContent-Length: 4\r\n\r\nok!!";

fn banner_row(i: usize) -> NewEntry {
    NewEntry::new(
        ToolSource::Proxy,
        shop(),
        HttpMessage::request(format!("GET /{i}/ HTTP/1.1\r\nHost: shop.test\r\n\r\n").into_bytes()),
        Some(HttpMessage::response(BANNER.as_bytes().to_vec())),
    )
}

/// §19 V4: 200 rows of one flaw (one key) are one row ×200 in the list,
/// reached with a handful of coalesced notices, not 200 (each one a full
/// view clone and a list update on the UI thread).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repeats_of_one_key_are_coalesced_and_still_counted_right() {
    let mut rig = RealEngine::start().await;
    rig.engine
        .handle()
        .scope()
        .set(Scope::new().include(ScopeRule::host("shop.test").expect("rule")));
    rig.engine
        .handle()
        .history()
        .expect("history")
        .insert((0..200).map(banner_row).collect())
        .await
        .expect("insert");
    rig.engine.handle().passive_drain().await;
    let book = rig.engine.handle().scan_issue_book();
    let entry = book
        .entries()
        .iter()
        .find(|e| e.key.check_id == "version-banner")
        .unwrap_or_else(|| panic!("HARNESS ERROR: no banner entry"));
    assert_eq!(entry.occurrences, 200, "HARNESS ERROR: live counting");

    let mut notices = Vec::new();
    let until = tokio::time::Instant::now() + Duration::from_secs(2);
    while let Ok(Some(n)) = tokio::time::timeout_at(until, rig.rx.recv()).await {
        if let EngineNotice::PassiveIssue { issue, .. } = &n {
            if issue.check_id == "version-banner" {
                notices.push(n);
            }
        }
    }
    let sent = notices.len();
    assert!(
        sent <= 20,
        "flood: 200 repeats of one key sent {sent} PassiveIssue notices (not coalesced)"
    );

    // The list the notices build still says ×200.
    let mut app = crate::testkit::App::sized(160, 40);
    app.install(Box::new(crate::tools::scanner::Scanner::default()));
    app.act(crate::action::Action::SelectTab(
        crate::tools::ToolId::Scanner.tab(),
    ));
    for n in notices {
        app.notice(n);
    }
    app.settle();
    let screen = app.screen();
    let name = entry.issue.name.clone();
    let line = screen
        .lines()
        .find(|l| l.contains(&name))
        .unwrap_or_else(|| panic!("list: no row for {name}:\n{screen}"));
    assert!(
        line.contains("200"),
        "count: the coalesced notices do not add up to ×200: {line:?}"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The project's `issues.jsonl` under the rig's data directory.
fn issues_file(root: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).ok()?.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.file_name().is_some_and(|n| n == "issues.jsonl") {
                return Some(p);
            }
        }
    }
    None
}

/// What a write would change: length, modification time, bytes.
fn file_state(p: &std::path::Path) -> (u64, std::time::SystemTime, Vec<u8>) {
    let m = std::fs::metadata(p).expect("metadata");
    (
        m.len(),
        m.modified().expect("mtime"),
        std::fs::read(p).expect("read"),
    )
}

/// §19 V4 (coordinator ruling): an *invisible* repeat is a row id the entry
/// has already counted (no ×N, confidence or severity change). A sweep over
/// counted rows is all invisible repeats: it sends no `PassiveIssue` and
/// does not mark the book dirty (`issues.jsonl` is not rewritten).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invisible_repeat_sends_no_notice_and_writes_nothing() {
    let mut rig = RealEngine::start().await;
    rig.engine
        .handle()
        .scope()
        .set(Scope::new().include(ScopeRule::host("shop.test").expect("rule")));
    rig.engine
        .handle()
        .history()
        .expect("history")
        .insert((0..5).map(banner_row).collect())
        .await
        .expect("insert");
    rig.engine.handle().passive_drain().await;
    // Past the writer's coalescing delay: the book is on disk.
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    let path = issues_file(rig.dir.path())
        .unwrap_or_else(|| panic!("HARNESS ERROR: no issues.jsonl was written"));
    let before = file_state(&path);
    // Drop what the live rows sent.
    while rig.rx.try_recv().is_ok() {}

    let id = rig.engine.handle().passive_sweep(None);
    rig.wait_for("sweep done", move |n| {
        matches!(
            n,
            EngineNotice::PassiveSweep {
                sweep,
                update: PassiveSweepUpdate::Done { .. },
            } if *sweep == id
        )
    })
    .await;
    let mut notices = rig
        .seen
        .iter()
        .filter(|n| matches!(n, EngineNotice::PassiveIssue { .. }))
        .count();
    let until = tokio::time::Instant::now() + Duration::from_millis(1_000);
    while let Ok(Some(n)) = tokio::time::timeout_at(until, rig.rx.recv()).await {
        if matches!(n, EngineNotice::PassiveIssue { .. }) {
            notices += 1;
        }
    }
    let book = rig.engine.handle().scan_issue_book();
    assert!(
        book.entries()
            .iter()
            .filter(|e| e.key.check_id == "version-banner")
            .all(|e| e.occurrences == 5),
        "HARNESS ERROR: the sweep changed a count"
    );
    assert_eq!(
        notices, 0,
        "invisible repeat: a sweep over counted rows sent {notices} PassiveIssue notices"
    );
    let after = file_state(&path);
    assert!(
        after == before,
        "invisible repeat: issues.jsonl was rewritten by a sweep that changed nothing (len {} → {})",
        before.0,
        after.0
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---------------------------------------------------------------------------
// QA re-check of the §19 fixes (467fa6ab): adversarial cases
// ---------------------------------------------------------------------------

/// What an App with the Scanner tool lists after `notices`.
fn listed(notices: Vec<EngineNotice>) -> String {
    let mut app = crate::testkit::App::sized(200, 60);
    app.install(Box::new(crate::tools::scanner::Scanner::default()));
    app.act(crate::action::Action::SelectTab(
        crate::tools::ToolId::Scanner.tab(),
    ));
    for n in notices {
        app.notice(n);
    }
    app.settle();
    app.screen()
}

/// The part of an issue name the lens issues table shows before it cuts
/// the check column (24 cells, then `…`).
fn shown(name: &str) -> String {
    name.chars().take(24).collect()
}

/// Every notice within `window`.
async fn notices_within(rig: &mut RealEngine, window: Duration) -> Vec<EngineNotice> {
    let mut out = std::mem::take(&mut rig.seen);
    let until = tokio::time::Instant::now() + window;
    while let Ok(Some(n)) = tokio::time::timeout_at(until, rig.rx.recv()).await {
        out.push(n);
    }
    out
}

/// `scanner-issues.md` §1: "Issue rows are now **kept** (`IssueBook`
/// persists with the scan tasks)". A passive issue booked before a restart
/// must be listed after it; the engine tells the UI passive issues only
/// through live `PassiveIssue` notices, so a reopened project's Issues
/// list has no passive rows although the book holds them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn passive_issues_in_the_stored_book_are_listed_after_a_restart() {
    let rig = RealEngine::start().await;
    rig.engine
        .handle()
        .scope()
        .set(Scope::new().include(ScopeRule::host("shop.test").expect("rule")));
    rig.engine
        .handle()
        .history()
        .expect("history")
        .insert((0..3).map(banner_row).collect())
        .await
        .expect("insert");
    rig.engine.handle().passive_drain().await;
    let name = rig
        .engine
        .handle()
        .scan_issue_book()
        .entries()
        .iter()
        .find(|e| e.key.check_id == "version-banner")
        .map(|e| e.issue.name.clone())
        .unwrap_or_else(|| panic!("HARNESS ERROR: no banner issue"));
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    let mut rig = rig.restart().await;
    rig.engine
        .handle()
        .scope()
        .set(Scope::new().include(ScopeRule::host("shop.test").expect("rule")));
    let notes = notices_within(&mut rig, Duration::from_secs(2)).await;
    assert!(
        rig.engine
            .handle()
            .scan_issue_book()
            .entries()
            .iter()
            .any(|e| e.key.check_id == "version-banner"),
        "HARNESS ERROR: the book did not survive the restart"
    );
    let screen = listed(notes);
    assert!(
        screen.contains(&shown(&name)),
        "kept rows: the stored passive issue {name:?} is not listed after a restart:\n{screen}"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A burst of distinct passive keys while the UI is busy: every key the
/// book gained must reach the list. `PassiveIssue` is `offer`ed (dropped
/// when the channel is full) and nothing resyncs the Scanner, so a dropped
/// *new* key never appears in the Issues list.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_burst_of_new_passive_keys_is_not_lost_to_a_full_channel() {
    let mut rig = RealEngine::start_with(64, |_| {}).await;
    rig.engine
        .handle()
        .scope()
        .set(Scope::new().include(ScopeRule::host("shop.test").expect("rule")));
    // 200 rows, each a different path with a stack trace: 200 keys of
    // `error-text-in-traffic` (keyed per path template; letters only, so
    // no two paths collapse into one template).
    let trace = "HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/html\r\nContent-Length: 34\r\n\r\nTraceback (most recent call last):";
    let rows: Vec<NewEntry> = (0..200u32)
        .map(|i| {
            let a = char::from(b'a' + u8::try_from(i % 26).unwrap_or(0));
            let b = char::from(b'a' + u8::try_from(i / 26).unwrap_or(0));
            NewEntry::new(
                ToolSource::Proxy,
                shop(),
                HttpMessage::request(
                    format!("GET /export/{a}{b}x HTTP/1.1\r\nHost: shop.test\r\n\r\n").into_bytes(),
                ),
                Some(HttpMessage::response(trace.as_bytes().to_vec())),
            )
        })
        .collect();
    // The UI is busy (reads nothing) while the burst is judged.
    rig.engine
        .handle()
        .history()
        .expect("history")
        .insert(rows)
        .await
        .expect("insert");
    rig.engine.handle().passive_drain().await;
    let booked = rig
        .engine
        .handle()
        .scan_issue_book()
        .entries()
        .iter()
        .filter(|e| e.key.check_id == "error-text-in-traffic")
        .count();
    assert!(booked >= 150, "HARNESS ERROR: {booked} keys booked");
    let notes = notices_within(&mut rig, Duration::from_secs(2)).await;
    let mut told = std::collections::HashSet::new();
    for n in &notes {
        if let EngineNotice::PassiveIssue { issue, .. } = n {
            if issue.check_id == "error-text-in-traffic" {
                told.insert(issue.context.clone());
            }
        }
    }
    assert_eq!(
        told.len(),
        booked,
        "lost: the book gained {booked} passive keys, the UI was told {} (the rest never appear in the Issues list)",
        told.len()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---------------------------------------------------------------------------
// QA re-check of QA-2620/2621 (854da917)
// ---------------------------------------------------------------------------

/// QA-2621 adversarial: the stored row comes back with its stored count
/// (×3), not as a single occurrence.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stored_passive_issue_comes_back_with_its_count() {
    let rig = RealEngine::start().await;
    rig.engine
        .handle()
        .scope()
        .set(Scope::new().include(ScopeRule::host("shop.test").expect("rule")));
    rig.engine
        .handle()
        .history()
        .expect("history")
        .insert((0..3).map(banner_row).collect())
        .await
        .expect("insert");
    rig.engine.handle().passive_drain().await;
    let name = rig
        .engine
        .handle()
        .scan_issue_book()
        .entries()
        .iter()
        .find(|e| e.key.check_id == "version-banner")
        .map(|e| e.issue.name.clone())
        .unwrap_or_else(|| panic!("HARNESS ERROR: no banner issue"));
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    let mut rig = rig.restart().await;
    let notes = notices_within(&mut rig, Duration::from_secs(2)).await;
    let screen = listed(notes);
    let row = screen
        .lines()
        .find(|l| l.contains(&shown(&name)))
        .unwrap_or_else(|| panic!("HARNESS ERROR: no row for {name}:\n{screen}"));
    assert!(
        row.contains(" 3 "),
        "count: the stored ×3 came back as {row:?}"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The implementer's flagged race: an issue booked live *before* the
/// stored book finished loading was already told to the UI (a coalesced
/// notice, count 1); the load then merges it into the stored entry and
/// tells the UI the merged count. The list must show the merged count
/// once (stored ×3 + live ×1 = ×4), not add the live one twice (×5).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_live_issue_booked_before_the_load_is_not_counted_twice_on_screen() {
    let dir = tempfile::tempdir().expect("dir");
    let tasks = dir.path().join("scanner").join("tasks.json");
    std::fs::create_dir_all(tasks.parent().expect("parent")).expect("mkdir");
    let key = host_key("version-banner", "shop.test");
    let mut stored = IssueBook::new();
    for row in 1..=3 {
        stored.record_row(
            key.clone(),
            &dummy("version-banner", 0.9, Severity::Info, row),
            row,
        );
    }
    std::fs::write(tasks.with_file_name("issues.jsonl"), stored.to_jsonl()).expect("write");

    let slot = super::scanner::TaskSlot::new(Some(tasks));
    // Live, before the load: booked on row 10 and told to the UI the way
    // the passive slot's coalescer tells it (one notice, count 1).
    let live = dummy("version-banner", 0.9, Severity::Info, 10);
    {
        let shared = slot.issues_shared();
        let mut book = shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        book.record_row(key.clone(), &live, 10);
    }
    let mut view = issue_view(&live);
    view.context = super::passive::passive_context(&key);
    let live_notice = EngineNotice::PassiveIssue {
        target: shop(),
        issue: Box::new(view),
        new: true,
        count: 1,
    };
    let (tx, mut rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    slot.clone().load(tx).await;
    assert_eq!(
        slot.issue_book().get(&key).map(|e| e.occurrences),
        Some(4),
        "HARNESS ERROR: the load did not merge to ×4"
    );
    let mut notes = vec![live_notice];
    while let Ok(n) = rx.try_recv() {
        notes.push(n);
    }
    let screen = listed(notes);
    // The issue row (the pane title also names the selected check).
    let row = screen
        .lines()
        .find(|l| l.contains("version-banner") && l.contains("shop.test"))
        .unwrap_or_else(|| panic!("HARNESS ERROR: no row:\n{screen}"));
    assert!(
        row.contains(" 4 ") && !row.contains(" 5 "),
        "race: stored ×3 + live ×1 shows as {row:?} (the live occurrence is counted twice)"
    );
}

/// The coalescer now *delivers* (waits for room). A UI that reads nothing
/// must not stall the insert/observer path, the passive queue or shutdown.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stalled_ui_blocks_neither_inserts_nor_passive_checks_nor_shutdown() {
    let rig = RealEngine::start_with(4, |_| {}).await;
    rig.engine
        .handle()
        .scope()
        .set(Scope::new().include(ScopeRule::host("shop.test").expect("rule")));
    let trace = "HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/html\r\nContent-Length: 34\r\n\r\nTraceback (most recent call last):";
    let handle = rig.engine.handle();
    let history = handle.history().expect("history");
    let work = async {
        for batch in 0..4u32 {
            let rows: Vec<NewEntry> = (0..50u32)
                .map(|i| {
                    let n = batch * 50 + i;
                    let a = char::from(b'a' + u8::try_from(n % 26).unwrap_or(0));
                    let b = char::from(b'a' + u8::try_from(n / 26).unwrap_or(0));
                    NewEntry::new(
                        ToolSource::Proxy,
                        shop(),
                        HttpMessage::request(
                            format!("GET /export/{a}{b}x HTTP/1.1\r\nHost: shop.test\r\n\r\n")
                                .into_bytes(),
                        ),
                        Some(HttpMessage::response(trace.as_bytes().to_vec())),
                    )
                })
                .collect();
            history.insert(rows).await.expect("insert");
            // Let several coalescing windows pass while nobody reads.
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        rig.engine.handle().passive_drain().await;
    };
    assert!(
        tokio::time::timeout(Duration::from_secs(10), work)
            .await
            .is_ok(),
        "stall: with a UI that reads nothing, inserts or the passive queue blocked"
    );
    let booked = rig
        .engine
        .handle()
        .scan_issue_book()
        .entries()
        .iter()
        .filter(|e| e.key.check_id == "error-text-in-traffic")
        .count();
    assert!(booked >= 150, "stall: only {booked} keys were judged");
    let RealEngine { engine, rx, .. } = rig;
    let stopped = tokio::time::timeout(
        Duration::from_secs(10),
        engine.shutdown(Duration::from_secs(3)),
    )
    .await;
    drop(rx);
    assert!(
        stopped.is_ok(),
        "stall: shutdown hung behind undelivered passive notices"
    );
}
