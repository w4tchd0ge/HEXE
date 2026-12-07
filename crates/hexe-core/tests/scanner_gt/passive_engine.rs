//! SC2 engine acceptance (plan §3 SC2, §5 "SC2-specific acceptance", §15):
//! the `kind = "passive"` TOML grammar (`signature` `in` / `header` /
//! `missing`, `[check.when]` `scheme` / `media_type`), scope, the body cap,
//! the never-blocking observer, the retroactive sweep, plugin passive
//! findings in the `IssueBook`, the `passive-baseline` profile and the
//! `IssueBook` write cap.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use hexe_core::findings::Severity;
use hexe_core::history::{HistoryId, HistoryStore, NewEntry, StoreOptions, ToolSource};
use hexe_core::http::{HttpMessage, Span};
use hexe_core::insertion::Context;
use hexe_core::matcher::{HitRecord, MatcherId, PayloadView};
use hexe_core::net::{Scheme, Target};
use hexe_core::plugin::{
    FindingSide, ObservedExchange, PassiveCheck, PluginContext, PluginFinding, PluginRegistry,
    SurfaceMeta,
};
use hexe_core::scanner::{
    load_builtin_profiles, Check, CheckInfo, CheckLoadError, CheckRegistry, InsertionTarget, Issue,
    IssueBook, NoFileResolver, PassiveExchange, PassiveRunner, MAX_BOOK_FILE, MAX_PASSIVE_BODY,
};

use crate::fixture::get;
use crate::passive::{counting_listener, html, json, resp, scope, store_ex, Ex, HARDENED, PAGE};

// --- the TOML grammar -----------------------------------------------------

/// A passive check using every new key.
const HSTS: &str = r#"
[check]
id = "t-hsts"
kind = "passive"
severity = "low"
[check.when]
scheme = ["https"]
media_type = ["text/html"]
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "signature"
  in = "response"
  header = "Strict-Transport-Security"
  missing = true
"#;

/// A request-side passive check.
const BASIC: &str = r#"
[check]
id = "t-basic"
kind = "passive"
severity = "medium"
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "signature"
  in = "request"
  header = "Authorization"
  patterns = ['(?i)^basic\s']
"#;

/// A header-scoped pattern: the version must be in `Server`, not the body.
const SERVER: &str = r#"
[check]
id = "t-server"
kind = "passive"
severity = "info"
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "signature"
  in = "response"
  header = "Server"
  patterns = ['/[0-9]+\.[0-9]+']
"#;

fn load(src: &str) -> Result<Check, CheckLoadError> {
    Check::from_toml(src.as_bytes(), &NoFileResolver)
}

fn loaded(src: &str) -> Check {
    load(src).unwrap_or_else(|e| panic!("unknown key: the passive check does not load: {e}"))
}

#[test]
fn a_passive_check_with_the_new_keys_loads() {
    for src in [HSTS, BASIC, SERVER] {
        let c = loaded(src);
        assert_eq!(
            format!("{:?}", c.kind()),
            "Passive",
            "{}: kind is not passive",
            c.id()
        );
    }
}

#[test]
fn bad_keys_in_a_passive_check_are_positioned_errors() {
    // The base loads, so each refusal is about the bad key.
    loaded(HSTS);
    // An unknown key in a matcher, in `[check.when]` and in `[check]`.
    for (from, to) in [
        ("  in = \"response\"", "  inn = \"response\""),
        (
            "media_type = [\"text/html\"]",
            "media_typ = [\"text/html\"]",
        ),
        ("severity = \"low\"", "severity = \"low\"\npassive = true"),
    ] {
        let src = HSTS.replace(from, to);
        let err = load(&src).expect_err("a bad key must not load");
        let msg = err.to_string();
        assert!(
            matches!(err, CheckLoadError::Toml(_)) && msg.contains("line "),
            "`{to}`: not a positioned TOML error: {msg}"
        );
    }
}

#[test]
fn bad_values_of_the_new_keys_are_refused() {
    // Each must be refused; first check the base loads, so a refusal is
    // about the value and not the grammar.
    loaded(HSTS);
    for (from, to) in [
        ("in = \"response\"", "in = \"sideways\""),
        ("scheme = [\"https\"]", "scheme = [\"gopher\"]"),
        ("missing = true", "missing = \"yes\""),
        ("header = \"Strict-Transport-Security\"", "header = \"\""),
    ] {
        let src = HSTS.replace(from, to);
        assert!(load(&src).is_err(), "`{to}` was accepted");
    }
    // `missing` with no `header` has nothing to miss.
    let src = HSTS.replace("  header = \"Strict-Transport-Security\"\n", "");
    assert!(
        load(&src).is_err(),
        "`missing` without `header` was accepted"
    );
}

/// Inspects one exchange with `check` (in scope).
fn inspect(check: &Check, ex: &Ex) -> Vec<Issue> {
    let runner = PassiveRunner::new()
        .with_check(check.clone())
        .with_scope(scope());
    let target = ex.target();
    let source = ToolSource::Proxy;
    runner.inspect(&PassiveExchange {
        id: HistoryId(1),
        source: &source,
        target: &target,
        request: ex.request.as_bytes(),
        response: ex.response.as_deref().map(str::as_bytes),
    })
}

#[test]
fn missing_header_scheme_and_media_type_semantics() {
    let c = loaded(HSTS);
    let no_hsts = html(&["X-Frame-Options: DENY"], PAGE);
    let fires = inspect(&c, &Ex::https(get("/", &[]), no_hsts.clone()));
    assert_eq!(fires.len(), 1, "no issue: HTTPS HTML without HSTS");
    assert_eq!(fires[0].check_id, "t-hsts");
    assert_eq!(fires[0].severity, Severity::Low);
    // The header name compares case-insensitively.
    let lower = html(&["strict-transport-security: max-age=600"], PAGE);
    assert!(
        inspect(&c, &Ex::https(get("/", &[]), lower)).is_empty(),
        "unexpected issue: the header is present in lower case"
    );
    // `when.scheme`.
    assert!(
        inspect(&c, &Ex::http(get("/", &[]), no_hsts)).is_empty(),
        "unexpected issue: plain HTTP is not in `when.scheme`"
    );
    // `when.media_type` reads the observed response.
    assert!(
        inspect(&c, &Ex::https(get("/", &[]), json(&[], "{}"))).is_empty(),
        "unexpected issue: JSON is not in `when.media_type`"
    );
}

#[test]
fn request_side_and_header_scoped_signatures() {
    let basic = loaded(BASIC);
    let ok = html(HARDENED, PAGE);
    let with_basic = get("/admin", &["Authorization: Basic aGV4ZTpwdw=="]);
    assert_eq!(
        inspect(&basic, &Ex::http(with_basic, ok.clone())).len(),
        1,
        "no issue: `in = \"request\"` did not read the request header"
    );
    let bearer = get("/admin", &["Authorization: Bearer hexeT0ken"]);
    assert!(
        inspect(&basic, &Ex::http(bearer, ok.clone())).is_empty(),
        "unexpected issue: a bearer token"
    );
    // The word in the response body only: not the request header.
    assert!(
        inspect(
            &basic,
            &Ex::http(get("/", &[]), html(&[], "<p>Authorization: Basic</p>"))
        )
        .is_empty(),
        "unexpected issue: `in = \"request\"` read the response"
    );

    let server = loaded(SERVER);
    assert_eq!(
        inspect(
            &server,
            &Ex::https(get("/", &[]), html(&["Server: nginx/1.25.3"], PAGE))
        )
        .len(),
        1,
        "no issue: the version in `Server`"
    );
    assert!(
        inspect(
            &server,
            &Ex::https(
                get("/", &[]),
                html(&["Server: nginx"], "<p>built with nginx/1.25.3</p>")
            )
        )
        .is_empty(),
        "unexpected issue: `header = \"Server\"` matched the body"
    );
}

// --- scope, cap, observer, sweep --------------------------------------------

fn banner(host: &str) -> Ex {
    Ex::https(
        crate::passive::get_on(host, "/", &[]),
        html(&["Server: Apache/2.4.57 (Unix)"], PAGE),
    )
    .at_host(host)
}

/// Stores `exs` through `runner`'s observer and drains it.
async fn observe_all(runner: &PassiveRunner, exs: &[Ex]) -> HistoryStore {
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .expect("store");
    store.set_insert_observer(runner.observer());
    for ex in exs {
        store_ex(&store, ex, None).await.expect("insert");
    }
    tokio::time::timeout(Duration::from_secs(30), runner.drain())
        .await
        .expect("HARNESS ERROR: the worker did not drain");
    store
}

fn builtin() -> PassiveRunner {
    PassiveRunner::builtin()
        .expect("built-ins load")
        .with_scope(scope())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn out_of_scope_history_rows_are_ignored() {
    let runner = builtin();
    observe_all(&runner, &[banner("other.test"), banner("shop.test")]).await;
    let book = runner.issue_book();
    let mine: Vec<_> = book
        .entries()
        .iter()
        .filter(|e| e.key.check_id == "version-banner")
        .collect();
    assert!(
        mine.iter().all(|e| e.key.host != "other.test"),
        "unexpected issue: an out-of-scope row was inspected"
    );
    assert_eq!(
        mine.len(),
        1,
        "no issue: the in-scope row was not reported ({} entries)",
        book.len()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_10_mib_body_is_scanned_only_up_to_the_cap() {
    const TEN_MIB: usize = 10 << 20;
    // The cap is stated, and below the body size.
    assert!(
        (64 << 10..TEN_MIB).contains(&MAX_PASSIVE_BODY),
        "the passive body cap {MAX_PASSIVE_BODY} is not a sane stated cap"
    );
    let err = "You have an error in your SQL syntax; check the manual";
    let filler = "a".repeat(TEN_MIB);
    let page = |body: String| {
        Ex::https(
            get("/report", &[]),
            resp(500, &["Content-Type: text/html"], &body),
        )
    };
    // The error past the cap: not read.
    let late = page(format!("<pre>{filler}{err}</pre>"));
    // The error before the cap, then 10 MiB: read, and the rest is not.
    let early = page(format!("<pre>{err}</pre>{filler}"));

    let runner = builtin();
    let started = Instant::now();
    observe_all(&runner, &[late]).await;
    assert!(
        runner
            .issue_book()
            .entries()
            .iter()
            .all(|e| e.key.check_id != "error-text-in-traffic"),
        "unexpected issue: text past the cap was scanned"
    );
    let runner = builtin();
    observe_all(&runner, &[early]).await;
    assert!(
        runner
            .issue_book()
            .entries()
            .iter()
            .any(|e| e.key.check_id == "error-text-in-traffic"),
        "no issue: the error text inside the cap was not found"
    );
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "two 10 MiB bodies took {:?}",
        started.elapsed()
    );
}

/// A plugin passive check that stalls until released (the stalled worker).
struct Stall {
    meta: SurfaceMeta,
    gate: Arc<(Mutex<bool>, Condvar)>,
    calls: Arc<AtomicUsize>,
}

impl PassiveCheck for Stall {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }
    fn inspect(&self, _ex: &ObservedExchange<'_>, _cx: &PluginContext) -> Vec<PluginFinding> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let (lock, cv) = &*self.gate;
        let mut open = lock.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = Instant::now() + Duration::from_secs(20);
        while !*open && Instant::now() < deadline {
            open = cv
                .wait_timeout(open, Duration::from_millis(100))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        Vec::new()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_observer_never_blocks_a_history_insert() {
    let reg = PluginRegistry::new();
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let calls = Arc::new(AtomicUsize::new(0));
    let _h = reg
        .register_passive_check(
            "t",
            Arc::new(Stall {
                meta: SurfaceMeta::current("t.passive.stall", "stall"),
                gate: gate.clone(),
                calls: calls.clone(),
            }),
        )
        .expect("register");
    let runner = builtin().with_plugins(reg);
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .expect("store");
    store.set_insert_observer(runner.observer());
    let started = Instant::now();
    for i in 0..200 {
        let ex = Ex::https(get(&format!("/r{i}"), &[]), html(HARDENED, PAGE));
        tokio::time::timeout(Duration::from_secs(5), store_ex(&store, &ex, None))
            .await
            .expect("a history insert waited on the stalled passive worker")
            .expect("insert");
    }
    let took = started.elapsed();
    // Release the worker, then let it finish.
    {
        let (lock, cv) = &*gate;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
        cv.notify_all();
    }
    tokio::time::timeout(Duration::from_secs(30), runner.drain())
        .await
        .expect("the worker drains after the stall");
    assert!(
        took < Duration::from_secs(10),
        "200 inserts took {took:?} behind a stalled worker"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retroactive_sweep_over_10k_rows_sends_nothing_and_is_idempotent() {
    let (target, connections) = counting_listener().await;
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .expect("store");
    let banners = [
        "Server: Apache/2.4.57 (Unix)",
        "X-Powered-By: PHP/8.2.10",
        "Via: 1.1 squid/5.7",
    ];
    let mut batch = Vec::new();
    for i in 0..10_000usize {
        let req = get(&format!("/items/{i}"), &[]);
        let resp = html(&[banners[i % banners.len()]], PAGE);
        batch.push(NewEntry::new(
            ToolSource::Proxy,
            target.clone(),
            HttpMessage::request(req.into_bytes()),
            Some(HttpMessage::response(resp.into_bytes())),
        ));
        if batch.len() == 500 {
            store
                .insert(std::mem::take(&mut batch))
                .await
                .expect("insert");
        }
    }
    let runner = builtin();
    let first = tokio::time::timeout(Duration::from_secs(120), runner.sweep(&store))
        .await
        .expect("the sweep did not finish in 120 s")
        .expect("sweep");
    let after_first = runner.issue_book().len();
    assert_eq!(
        first.rows, 10_000,
        "no issue: the sweep read {} rows",
        first.rows
    );
    assert!(after_first > 0, "no issue: the sweep booked nothing");
    let second = runner.sweep(&store).await.expect("sweep again");
    assert_eq!(second.rows, 10_000);
    assert_eq!(
        runner.issue_book().len(),
        after_first,
        "dedup: a second sweep changed the issue count"
    );
    assert_eq!(second.issues, 0, "dedup: a second sweep booked new issues");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        connections.load(Ordering::SeqCst),
        0,
        "egress: the sweep connected to the rows' target"
    );
}

// --- plugin passive findings -------------------------------------------------

/// A plugin passive check flagging a benign marker in the response body.
struct Marker {
    meta: SurfaceMeta,
}

const MARKER: &[u8] = b"hexePluginMarker";

impl PassiveCheck for Marker {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }
    fn inspect(&self, ex: &ObservedExchange<'_>, _cx: &PluginContext) -> Vec<PluginFinding> {
        let Some(resp) = ex.response else {
            return Vec::new();
        };
        let bytes = resp.as_bytes();
        let Some(at) = bytes.windows(MARKER.len()).position(|w| w == MARKER) else {
            return Vec::new();
        };
        vec![PluginFinding {
            title: "Marker seen".into(),
            severity: Severity::Medium,
            detail: "The plugin's marker is in the response.".into(),
            side: FindingSide::Response,
            span: Some(Span::new(at, at + MARKER.len())),
        }]
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_passive_findings_land_in_the_issue_book() {
    let reg = PluginRegistry::new();
    let _h = reg
        .register_passive_check(
            "t",
            Arc::new(Marker {
                meta: SurfaceMeta::current("t.passive.marker", "marker"),
            }),
        )
        .expect("register");
    let runner = PassiveRunner::new().with_scope(scope()).with_plugins(reg);
    let body = "<p>hexePluginMarker</p>";
    let store = observe_all(&runner, &[Ex::https(get("/", &[]), html(HARDENED, body))]).await;
    let book = runner.issue_book();
    let Some(e) = book
        .entries()
        .iter()
        .find(|e| e.issue.check_id.contains("t.passive.marker"))
    else {
        panic!(
            "no issue: the plugin finding did not reach the IssueBook ({} entries)",
            book.len()
        );
    };
    assert_eq!(e.issue.severity, Severity::Medium, "grade: plugin severity");
    let span = e
        .issue
        .hit
        .spans
        .first()
        .expect("evidence: the plugin's span is not on the issue");
    let rec = store
        .get(HistoryId(span.txn.0))
        .await
        .expect("get")
        .expect("row");
    let resp = rec.response.expect("response");
    let slice = &resp.as_bytes()[span.byte_range.start as usize..span.byte_range.end as usize];
    assert_eq!(slice, MARKER, "evidence: the span is not the plugin's");

    // Out of scope: the plugin's finding is not booked either.
    let reg2 = PluginRegistry::new();
    let _h2 = reg2
        .register_passive_check(
            "t",
            Arc::new(Marker {
                meta: SurfaceMeta::current("t.passive.marker", "marker"),
            }),
        )
        .expect("register");
    let runner2 = PassiveRunner::new().with_scope(scope()).with_plugins(reg2);
    observe_all(
        &runner2,
        &[Ex::https(get("/", &[]), html(HARDENED, body)).at_host("other.test")],
    )
    .await;
    assert!(
        runner2.issue_book().is_empty(),
        "unexpected issue: an out-of-scope row reached the plugin's book"
    );
}

// --- the profile ---------------------------------------------------------------

#[test]
fn the_passive_baseline_profile_holds_only_passive_checks() {
    let profiles = load_builtin_profiles().expect("profiles load");
    let Some(p) = profiles.iter().find(|p| p.id() == "passive-baseline") else {
        panic!("unknown check: no built-in profile `passive-baseline`");
    };
    let members = p.member_ids();
    assert!(!members.is_empty(), "`passive-baseline` has no members");
    let passive = PassiveRunner::builtin().expect("built-ins").check_ids();
    let active = CheckRegistry::builtin().expect("registry");
    for m in members {
        assert!(
            passive.iter().any(|c| c == m),
            "`passive-baseline` member `{m}` is not a passive check"
        );
        if let Some(c) = active.get(m) {
            assert_eq!(
                format!("{:?}", c.kind()),
                "Passive",
                "`passive-baseline` member `{m}` is an active check"
            );
        }
    }
    for c in crate::catalogue::PASSIVE_CHECKS {
        assert!(
            p.member_ids().contains(c),
            "`passive-baseline` does not include `{c}`"
        );
    }
}

// --- the IssueBook write cap (§15) ---------------------------------------------

/// A book whose uncapped JSON Lines would exceed the read cap.
fn oversized_book() -> (IssueBook, usize) {
    let check = CheckRegistry::builtin()
        .expect("registry")
        .get("reflected-input")
        .cloned()
        .expect("reflected-input");
    let payload = vec![b'p'; 4096];
    let mut book = IssueBook::new();
    let n = 2_600usize;
    for i in 0..n {
        let target = InsertionTarget::template(
            Target::new(Scheme::Https, "shop.test", 443),
            HttpMessage::request(
                format!("GET /p/a{i} HTTP/1.1\r\nHost: shop.test\r\n\r\n").into_bytes(),
            ),
        );
        let issue = Issue {
            check_id: "reflected-input".into(),
            name: "Reflected input".into(),
            severity: Severity::Low,
            tags: Vec::new(),
            confidence: 0.7,
            insertion: Context::PathSegment,
            payload: PayloadView::transformed(payload.clone(), payload.clone()),
            hit: HitRecord::empty(MatcherId::new("reflect"), 0.7),
            origin_ref: format!("scan/{i}"),
            info: Arc::new(CheckInfo::default()),
            oast: Vec::new(),
        };
        book.record(&check, &target, &issue);
    }
    (book, n)
}

#[test]
fn an_oversized_issue_book_is_capped_on_write_and_reloads_whole() {
    let (book, n) = oversized_book();
    assert_eq!(
        book.len(),
        n,
        "HARNESS ERROR: the book did not take {n} entries"
    );
    let text = book.to_jsonl();
    assert!(
        text.len() as u64 <= MAX_BOOK_FILE,
        "write cap: the book wrote {} bytes, the reader refuses more than {MAX_BOOK_FILE} \
         (the next load would quarantine it)",
        text.len()
    );
    let (back, skipped) = IssueBook::from_jsonl_bytes(text.as_bytes());
    assert_eq!(skipped, 0, "write cap: the capped file has bad lines");
    assert!(!back.is_empty(), "write cap: the capped file is empty");
    // Rotation keeps the newest flaws.
    let newest = &book.entries()[n - 1].key;
    assert!(
        back.get(newest).is_some(),
        "write cap: the newest entry was dropped instead of the oldest"
    );
}
