//! `web-cache-deception` (M4/SR4, roadmap §5 M4, CWE-525): TP, safe twins,
//! FP traps and the roadmap cases — matched (a shared cache stores the
//! personalised suffixed response and serves it to the anonymous
//! re-request), not matched (session-keyed cache, suffix 404s, no cache
//! layer), inconclusive (the detect step's answer cut at the client's size
//! limit) and the budget cap (a patched `max_requests` that leaves payload
//! steps unsent ends inconclusive, never "clean").
//!
//! Design (see the TOML header for the full contract): step `personal` is
//! the check's one `insertion` step — the suffix payload is baked at
//! `path.suffix` and the request keeps its session cookie. Step `anon`
//! re-sends the request under test (`source = "original"`) with the same
//! suffix patched back on (`path.suffix` rewrite reading
//! `{{payload.transformed}}` — the payload shapes avoid every character
//! the path encoding would transform, so both steps produce byte-identical
//! URLs), the Cookie and Authorization headers rewritten to an invalid
//! marker and `no_cookie_jar`, so it is anonymous even though the request
//! under test carries an explicit session header. The nonce in the suffix
//! makes every probe URL fresh. compile() allows exactly one insertion
//! step, which is why the second step is `original` + rewrites rather than
//! a second insertion step.
//!
//! The personalised marker is a REQUIRED scan-time parameter
//! (`personalised_markers`, at least 4 characters): every fixture that runs
//! supplies it via `.param(MARKER_PARAM, MARKER)`; without it the run is
//! refused before any send — pinned by the standalone tests
//! `wcd_without_marker_is_refused_before_any_send` and
//! `wcd_short_marker_is_refused_before_any_send` (mirroring sc6.rs), which
//! also assert zero requests reached the server.
//!
//! The fixture apps judge the SESSION, not a marker word: the personalised
//! page (carrying the marker) is served only to the test session cookie;
//! every other cookie — including the `hexeANON=…` rewrite marker — gets
//! the anonymous page. `twin_no_cache` pins the record deviation: the
//! record wants "no cache layer" to read INCONCLUSIVE, the engine reads a
//! missed member as not-matched (Quiet) — no engine change made, gap
//! listed in REPORT.md. `trap_echo_path` pins that a page reflecting the
//! request path (the suffix echoed in the body) stays quiet: the marker
//! must come from the identity, not from the URL. `trap_no_cookie` pins
//! that a cookieless request under test (the header rewrites resolve to no
//! point and are skipped, never faked) stays quiet. Nothing leaves
//! loopback.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use hexe_core::findings::Severity;
use hexe_core::scanner::ScanError;

use crate::assert::{describe, fixture, run_or_panic};
use crate::fixture::{app, get, grade, AppFactory, Band, Case, Evidence, Expect, Fixture, RunOpts};
use crate::req::Req;
use crate::server::{App, Body, Ctx, Reply};

/// The web-cache-deception check (M4 family; the SR3 siblings live in `sr3*.rs`).
const WCD: &str = "web-cache-deception";

/// The scan-time parameter naming the personalised marker.
const MARKER_PARAM: &str = "personalised_markers";

/// The marker text the fixtures supply as the parameter value (regex-safe).
const MARKER: &str = "hexeWCD7f3a9b2c";

/// The test session cookie the request under test carries.
const SESSION: &str = "session=hexe-test-user";

/// The personalised URL under test.
const ACCOUNT: &str = "/app/1/account";

/// A plain 404 page.
const NOT_FOUND: &str =
    "<html><head><title>404 Not Found</title></head><body><h1>Not Found</h1></body></html>";

/// A static page no identity ever personalises (the budget-cut app).
const STATIC_PAGE: &str = "<html><body><h1>Shop</h1><p>Fresh offers every day.</p></body></html>";

/// The personalised page only the signed-in test identity sees.
fn personal_page() -> String {
    format!("<html><body><h1>Account</h1><p>Signed in as {MARKER}</p></body></html>")
}

/// The anonymous answer (a sign-in prompt, no marker).
fn anon_page() -> &'static str {
    "<html><body><h1>Account</h1><p><a href=\"/login\">Sign in</a></p></body></html>"
}

/// Whether the request carries the test session (any other cookie —
/// including the anon rewrite marker — is anonymous).
fn signed_in(req: &Req) -> bool {
    req.header("cookie").is_some_and(|c| c.contains(SESSION))
}

/// The client's body cap in the truncation fixture.
const TRUNC_CAP: usize = 4096;

/// A 200 whose body streams far past [`TRUNC_CAP`] (the client cuts it).
fn huge() -> Reply {
    let mut r = Reply::ok("");
    r.body = Body::Huge(256 * 1024);
    r
}

#[derive(Clone, Copy, Default)]
struct Cache {
    /// A shared cache stores and serves repeats (else every answer is fresh).
    cached: bool,
    /// The cache key includes the cookie (a per-user cache).
    keyed_on_cookie: bool,
    /// Unknown static-looking suffixes 404 instead of reaching the app.
    suffix_404: bool,
    /// A cache hit streams a huge body (the truncation fixture).
    huge_on_hit: bool,
}

/// The cache, by key: what a test reads after the run.
type CacheStore = Arc<Mutex<HashMap<String, String>>>;

/// A personalised page behind a toy cache. The cache key is the path (plus
/// the cookie when configured); a hit carries the storage-proof headers
/// (`Age`, `X-Cache: HIT`), a miss none.
fn cache_app(c: Cache, store: CacheStore) -> App {
    Arc::new(move |req: &Req, _ctx: &Ctx| {
        if c.suffix_404 && req.path != ACCOUNT {
            return Reply::new(404, NOT_FOUND);
        }
        let mut key = req.path.clone();
        if c.keyed_on_cookie {
            key.push('|');
            key.push_str(&req.header("cookie").unwrap_or_default());
        }
        if c.cached && store.lock().unwrap().contains_key(&key) {
            if c.huge_on_hit {
                return huge().header("Age", "5").header("X-Cache", "HIT");
            }
            let body = store.lock().unwrap().get(&key).cloned().unwrap_or_default();
            return Reply::ok(body).header("Age", "5").header("X-Cache", "HIT");
        }
        let body = if signed_in(req) {
            personal_page()
        } else {
            anon_page().to_owned()
        };
        if c.cached {
            store.lock().unwrap().insert(key, body.clone());
        }
        Reply::ok(body)
    })
}

/// A fresh cache per run (stateful apps start clean).
fn cache_factory(c: Cache) -> AppFactory {
    Arc::new(move || cache_app(c, CacheStore::default()))
}

/// The request under test: the personalised URL with the test session.
fn account_request() -> String {
    get(ACCOUNT, &["Cookie: session=hexe-test-user"])
}

/// Every `web-cache-deception` fixture.
pub fn all() -> Vec<Fixture> {
    let shared = Cache {
        cached: true,
        ..Cache::default()
    };
    vec![
        // TP: the shared cache stores the personalised suffixed answer and
        // serves it to the anonymous re-request — marker + storage-proof
        // headers on the anon answer, mode "all" needs both members.
        Fixture::new(
            WCD,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            account_request(),
            "@path.suffix",
            cache_factory(shared),
        )
        .param(MARKER_PARAM, MARKER)
        .evidence(Evidence::Span(MARKER)),
        // Safe twin: the cache key includes the session cookie — the
        // anonymous re-request misses and gets its own anonymous answer.
        Fixture::new(
            WCD,
            "twin_session_keyed",
            Case::Twin,
            Expect::Quiet,
            account_request(),
            "@path.suffix",
            cache_factory(Cache {
                keyed_on_cookie: true,
                ..shared
            }),
        )
        .param(MARKER_PARAM, MARKER),
        // Safe twin: unknown static-looking suffixes 404 — nothing is
        // stored, nothing leaks.
        Fixture::new(
            WCD,
            "twin_suffix_404",
            Case::Twin,
            Expect::Quiet,
            account_request(),
            "@path.suffix",
            cache_factory(Cache {
                suffix_404: true,
                ..shared
            }),
        )
        .param(MARKER_PARAM, MARKER),
        // Safe twin: no cache layer at all — the anonymous re-request gets
        // a fresh anonymous answer. The record wants this INCONCLUSIVE ("no
        // cache headers present"); the engine reads a missed member as
        // not-matched — deviation recorded in the record's Built note and
        // REPORT.md, no engine change made.
        Fixture::new(
            WCD,
            "twin_no_cache",
            Case::Twin,
            Expect::Quiet,
            account_request(),
            "@path.suffix",
            cache_factory(Cache::default()),
        )
        .param(MARKER_PARAM, MARKER),
        // Trap: a page reflecting the request path (the suffix echoed in
        // the body) on every answer — the marker never appears (it comes
        // from the identity, not the URL), so the signature misses.
        Fixture::new(
            WCD,
            "trap_echo_path",
            Case::Trap("echo-path"),
            Expect::Quiet,
            account_request(),
            "@path.suffix",
            app(|req: &Req, _ctx: &Ctx| {
                Reply::ok(format!(
                    "<html><body><p>Path: {}</p></body></html>",
                    req.path
                ))
            }),
        )
        .param(MARKER_PARAM, MARKER),
        // Trap: a cookieless request under test — the Cookie/Authorization
        // rewrites resolve to no point and are skipped (never faked), both
        // steps stay anonymous, no marker ever appears.
        Fixture::new(
            WCD,
            "trap_no_cookie",
            Case::Trap("no-cookie"),
            Expect::Quiet,
            get(ACCOUNT, &[]),
            "@path.suffix",
            cache_factory(shared),
        )
        .param(MARKER_PARAM, MARKER),
        // The detect step's answer cut at the client's size limit (a cache
        // hit streaming past the cap) is not judged.
        Fixture::new(
            WCD,
            "inconclusive_truncated",
            Case::Twin,
            Expect::InconclusiveBecause("size limit"),
            account_request(),
            "@path.suffix",
            cache_factory(Cache {
                huge_on_hit: true,
                ..shared
            }),
        )
        .param(MARKER_PARAM, MARKER)
        .client_cap(TRUNC_CAP),
        // Budget cap: a static page never matches, so both payloads run;
        // the patched cap leaves payload steps unsent — the run ends
        // inconclusive, never "clean".
        Fixture::new(
            WCD,
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            account_request(),
            "@path.suffix",
            app(|_req: &Req, _ctx: &Ctx| Reply::ok(STATIC_PAGE)),
        )
        .param(MARKER_PARAM, MARKER)
        .patch("max_requests = 8", "max_requests = 2"),
        Fixture::na(
            WCD,
            "var_param",
            Case::Variant("param"),
            "param.value is not in the check's contexts",
        ),
        Fixture::na(
            WCD,
            "var_header",
            Case::Variant("header"),
            "header.value is not in the check's contexts",
        ),
        Fixture::na(
            WCD,
            "var_json",
            Case::Variant("json"),
            "body.json.value is not in the check's contexts",
        ),
    ]
}

crate::fixture_tests!(
    "web-cache-deception";
    tp, twin_session_keyed, twin_suffix_404, twin_no_cache, trap_echo_path, trap_no_cookie,
    inconclusive_truncated, budget_cut
);
crate::standard_tests!("web-cache-deception");

/// `personalised_markers` is required: without it the run is refused before
/// any send (no traffic on a run that cannot judge). Mirrors
/// `nv_without_markers_is_refused_before_any_send` in sr4_negative.rs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wcd_without_marker_is_refused_before_any_send() {
    let f = fixture(WCD, "tp");
    let run = run_or_panic(
        &f,
        RunOpts {
            check_params: Some(Vec::new()),
            ..RunOpts::default()
        },
    )
    .await;
    match &run.report {
        Err(ScanError::MissingParams { missing, .. }) => {
            assert!(missing.iter().any(|m| m == MARKER_PARAM), "{missing:?}")
        }
        Err(e) => panic!("{}: unexpected error {e}", f.id),
        Ok(r) => panic!(
            "{}: ran without `{MARKER_PARAM}`: {}",
            f.id,
            describe(&r.verdict)
        ),
    }
    assert_eq!(run.server.in_count(), 0, "{}: sent without marker", f.id);
}

/// A marker shorter than 4 bytes (`OK`, `1`, whitespace) is refused before
/// any send, naming the parameter. Mirrors
/// `nv_short_marker_is_refused_before_any_send` in sr4_negative.rs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wcd_short_marker_is_refused_before_any_send() {
    let f = fixture(WCD, "tp");
    for marker in ["OK", "1", "  ok  "] {
        let run = run_or_panic(
            &f,
            RunOpts {
                check_params: Some(vec![(MARKER_PARAM, marker.to_owned())]),
                ..RunOpts::default()
            },
        )
        .await;
        match &run.report {
            Err(ScanError::ParamRefused { name, .. }) => assert_eq!(name, MARKER_PARAM),
            Err(e) => panic!("{}: marker {marker:?}: unexpected error {e}", f.id),
            Ok(r) => panic!(
                "{}: marker {marker:?} too short, yet ran: {}",
                f.id,
                describe(&r.verdict)
            ),
        }
        assert_eq!(
            run.server.in_count(),
            0,
            "{}: sent with a short marker {marker:?}",
            f.id
        );
    }
}
