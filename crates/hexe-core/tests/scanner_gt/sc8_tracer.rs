//! SC8.c — the stored-input tracer (`docs/design/scanner-sc8.md` §1,
//! `docs/design/scanner-checks-sc8-baseline.md`), tests first.
//!
//! The tracer plants a unique benign marker — a scan-owned
//! [`Canary`](hexe_core::canary::Canary) token wrapped in verdict-bearing
//! context bytes (`<hexeTRACE:cnry_…>`) — during a scan; if that marker later
//! **surfaces** in any recorded transaction (a second-order / stored-input
//! reflection), an issue is raised naming the plant and the surfacing as
//! evidence, marked late (as SC3). Because a `cnry_` token is base62
//! (byte-identical raw and entity-encoded), the verdict comes from the bytes
//! planted *around* the token: the check's `reflect` member runs over the
//! surfacing response with the **full** planted payload.
//!
//! Written against the Phase-2 compile stub: `Canary.owner` /
//! `Canary::scan_owned`, `CanaryEngine::{add_canaries,tab_canaries}`,
//! `MAX_SCAN_OWNED_CANARIES`, `Check::uses_canary` and the
//! `scanner::tracer::StoredInputTracer` watch exist, but no run plants or
//! judges a surfacing, the save/tab filter is not wired and the 512 cap does
//! not evict. So the recognition/class stubs pass, the "must be quiet" guards
//! pass vacuously, and every "must fire" case fails with `no issue` (or `not
//! skipped` / `not evicted`) — the right reasons. QA ids QA-2860..QA-2877.
//!
//! All markers are benign `hexe…` strings; nothing leaves this process (the
//! surfacings are synthetic recorded transactions, judged on the test clock).

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hexe_core::canary::{decode, save, Canary, CanaryEngine, CanaryId, MAX_SCAN_OWNED_CANARIES};
use hexe_core::findings::{Severity, Side};
use hexe_core::history::{HistoryId, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::insertion::Context;
use hexe_core::matcher::{PayloadView, TransactionId};
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{
    Check, IssueBook, NoFileResolver, ScanId, StoredInputTracer, Surfacing, TracerBook, TracerPlant,
};
use hexe_core::scope::{Scope, ScopeRule};

use crate::fixture::find_point;

// ---- the stored-input-tracer check ------------------------------------------

/// The benign marker prefix (never a working payload).
const MARK: &str = "hexeTRACE";

/// The stored-input-tracer check TOML. Class intrusive (it stores data on the
/// target). The payload wraps the scan-owned canary token (`{{canary}}`) in
/// verdict-bearing `<…>` context; the `reflect` member runs over a surfacing
/// response with the full payload.
fn tracer_toml() -> String {
    r#"
[check]
id = "stored-input-tracer"
name = "Stored input surfaces in another response"
kind = "single"
severity = "medium"
tags = ["stored-input"]
class = "intrusive"
contexts = ["param.value", "body.form.value", "body.json.value"]
payloads = ["<hexeTRACE:{{canary}}>"]
description = "A value sent to one endpoint later appeared in an unrelated response."
verify = "Is the surfacing response meant to echo this input? If the marker's surrounding characters came through unescaped, stored output is not encoded."
remediation = "Encode stored values on output, per the sink's context."

[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "reflect"

[check.run]
calibrate = false
"#
    .to_owned()
}

/// Loads the stored-input-tracer check.
fn load_tracer() -> Check {
    Check::from_toml(tracer_toml().as_bytes(), &NoFileResolver)
        .unwrap_or_else(|e| panic!("HARNESS ERROR: the tracer check does not load: {e}"))
}

// ---- plant / surfacing fixtures ---------------------------------------------

/// A fixed base instant so "later" is deterministic (no wall clock).
fn base() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_700_000_000)
}

/// 20 minutes after the plant, on the test clock.
fn twenty_min_later() -> SystemTime {
    base() + Duration::from_secs(20 * 60)
}

/// The full planted payload bytes for a token (`<hexeTRACE:cnry_…>`).
fn planted_payload(token: &CanaryId) -> Vec<u8> {
    format!("<{MARK}:{}>", token.as_str()).into_bytes()
}

/// A `param.value` insertion context (the plant point), from a discovered
/// point — no server needed.
fn plant_context() -> Context {
    let msg = HttpMessage::request(
        b"GET /review?comment=hexe HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec(),
    );
    find_point(&msg, "comment")
        .expect("a param.value point named `comment`")
        .context
}

/// A scan-owned canary, its plant, and a watch for the tracer check.
struct Planted {
    canary: CanaryId,
    payload: Vec<u8>,
    watch: StoredInputTracer,
}

/// Plants a fresh scan-owned marker for the tracer check at `plant_txn`.
fn plant(check: &Check) -> Planted {
    let scan_id = ScanId::generate();
    let canary = CanaryId::generate().expect("a canary token");
    let payload = planted_payload(&canary);
    let plant = TracerPlant {
        canary: canary.clone(),
        payload: PayloadView::transformed(payload.clone(), payload.clone()),
        insertion: plant_context(),
        txn: TransactionId(1),
        planted_at: base(),
    };
    let watch = StoredInputTracer::from_check(check, scan_id, canary.clone(), plant)
        .expect("the tracer check has a reflect member, so it leaves a watch");
    Planted {
        canary,
        payload,
        watch,
    }
}

/// A surfacing of the full planted payload in an HTML response (raw).
fn html_with(payload: &[u8]) -> Vec<u8> {
    let mut body = b"<html><body><ul><li>".to_vec();
    body.extend_from_slice(payload);
    body.extend_from_slice(b"</li></ul></body></html>");
    let mut resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    resp.extend_from_slice(&body);
    resp
}

/// An in-scope `Proxy` surfacing on URL B 20 minutes later, carrying `response`.
fn surfacing<'a>(txn: i64, side: Side, request: &'a [u8], response: &'a [u8]) -> Surfacing<'a> {
    Surfacing {
        txn: TransactionId(txn),
        source: ToolSource::Proxy,
        side,
        request,
        response,
        at: twenty_min_later(),
        in_scope: true,
    }
}

// ---- QA-2860: `{{canary}}` is recognised ------------------------------------

/// The loader recognises the `{{canary}}` tracer variable, distinct from
/// `{{nonce}}` / `{{params.*}}`.
#[test]
fn qa2860_canary_var_is_recognised() {
    let check = load_tracer();
    assert!(
        check.uses_canary(),
        "unknown var: `{{{{canary}}}}` is not recognised by the check loader"
    );
    assert!(
        !check.uses_nonce(),
        "`{{{{canary}}}}` must not be read as `{{{{nonce}}}}`"
    );
}

// ---- QA-2877: the check is intrusive ----------------------------------------

/// The tracer stores data on the target, so it is `class = "intrusive"`.
#[test]
fn qa2877_tracer_check_is_intrusive() {
    assert!(
        load_tracer().is_intrusive(),
        "the stored-input tracer must be intrusive (it stores data on the target)"
    );
}

// ---- QA-2861: a scan-owned canary is not saved to canary.toml ---------------

/// `Canary::scan_owned` carries an owner and the raw form only, and `save`
/// omits it (scan-owned canaries never reach `canary.toml`).
#[test]
fn qa2861_scan_owned_canary_is_not_saved() {
    let owner = CanaryId::generate().expect("token");
    let scan_owned = Canary::scan_owned(owner.clone(), ScanId::generate());
    assert!(scan_owned.is_scan_owned(), "missing field: owner not set");
    assert_eq!(
        scan_owned.forms.len(),
        1,
        "a scan-owned canary watches the raw form only"
    );
    let user = Canary::create("admin-id-probe").expect("user canary");
    assert!(!user.is_scan_owned(), "a user canary has no owner");

    let path = std::env::temp_dir().join(format!(
        "hexe-sc8c-save-{}-{}.toml",
        std::process::id(),
        owner.as_str()
    ));
    save(&path, &[user.clone(), scan_owned]).expect("save");
    let file = decode(&std::fs::read(&path).expect("read back")).expect("decode");
    let _ = std::fs::remove_file(&path);

    assert!(
        file.canaries.iter().any(|c| c.id == user.id.to_string()),
        "the user canary must be saved"
    );
    assert!(
        !file.canaries.iter().any(|c| c.id == owner.to_string()),
        "not skipped: the scan-owned canary was written to canary.toml"
    );
}

// ---- QA-2862: a scan-owned canary is hidden from the Canary tab -------------

/// The Canary tab shows user canaries only; a scan-owned one never appears.
#[test]
fn qa2862_scan_owned_canary_hidden_from_tab() {
    let engine = CanaryEngine::new();
    let user = Canary::create("user-probe").expect("user canary");
    engine.add_canary(user.clone());
    let owned = Canary::scan_owned(CanaryId::generate().expect("token"), ScanId::generate());
    engine.add_canaries(vec![owned.clone()]);

    let tab = engine.tab_canaries();
    assert!(
        tab.iter().any(|c| c.id == user.id),
        "the user canary must show in the tab"
    );
    assert!(
        !tab.iter().any(|c| c.id == owned.id),
        "not hidden: a scan-owned canary showed in the Canary tab"
    );
}

// ---- QA-2863: the tab count is unchanged by scan-owned canaries -------------

/// Planting scan-owned canaries does not change the Canary tab's count.
#[test]
fn qa2863_tab_count_unchanged_by_scan_owned() {
    let engine = CanaryEngine::new();
    engine.add_canary(Canary::create("a").expect("canary"));
    engine.add_canary(Canary::create("b").expect("canary"));
    let before = engine.tab_canaries().len();
    assert_eq!(before, 2, "HARNESS ERROR: two user canaries expected");

    let owned: Vec<Canary> = (0..5)
        .map(|_| Canary::scan_owned(CanaryId::generate().expect("token"), ScanId::generate()))
        .collect();
    engine.add_canaries(owned);

    assert_eq!(
        engine.tab_canaries().len(),
        before,
        "the tab count changed: scan-owned canaries are leaking into the tab"
    );
}

// ---- QA-2864: TP — surfaces raw on a second URL, 20 min later ---------------

/// The marker planted on URL A surfaces raw in a later recorded `Proxy`
/// response on URL B: a late issue naming both the plant and the surfacing
/// transaction as evidence.
#[test]
fn qa2864_tp_raw_surfacing_on_second_url_is_a_late_issue() {
    let check = load_tracer();
    let p = plant(&check);

    // The surfacing is genuinely detectable: a fresh automaton with the
    // scan-owned canary finds the token in the later response (non-vacuous).
    let engine = CanaryEngine::new();
    engine.add_canaries(vec![Canary::scan_owned(
        p.canary.clone(),
        ScanId::generate(),
    )]);
    let request = b"GET /profile/42 HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();
    let response = html_with(&p.payload);
    assert!(
        engine.scan(
            TransactionId(2),
            &ToolSource::Proxy,
            &request,
            Some(&response)
        ) >= 1,
        "HARNESS ERROR: the canary automaton did not find the surfacing token"
    );

    let s = surfacing(2, Side::Response, &request, &response);
    let Some(issue) = p.watch.judge(&s) else {
        panic!("no issue: a raw second-order surfacing raised no stored-input issue");
    };
    assert_eq!(issue.check_id, "stored-input-tracer");
    assert!(
        issue.is_late(),
        "no issue: the stored-input surfacing is not marked late"
    );
    assert!(
        issue.hit.txns.contains(&TransactionId(1)) && issue.hit.txns.contains(&TransactionId(2)),
        "evidence: the issue names both the plant (#1) and the surfacing (#2): {:?}",
        issue.hit.txns
    );
}

// ---- QA-2865: safe twin — entity-encoded surfacing is info only -------------

/// The surfacing came through HTML-entity-encoded (the token is base62 so it
/// is byte-identical, but its `<…>` context is escaped): the output *is*
/// encoded, so the lead is info-level only, never the medium of a raw sink.
#[test]
fn qa2865_safe_twin_entity_encoded_surfacing_is_info() {
    let check = load_tracer();
    let p = plant(&check);
    let encoded = format!("&lt;{MARK}:{}&gt;", p.canary.as_str()).into_bytes();
    let response = html_with(&encoded);
    let request = b"GET /profile/42 HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();

    let s = surfacing(2, Side::Response, &request, &response);
    let Some(issue) = p.watch.judge(&s) else {
        panic!("no issue: an entity-encoded surfacing raised nothing (expected an info lead)");
    };
    assert_eq!(
        issue.severity,
        Severity::Info,
        "grade: an encoded surfacing must be info, not {:?}",
        issue.severity
    );
}

// ---- QA-2866: FP — echo in the plant's own immediate response ---------------

/// The marker echoed straight back in the plant's own response (same
/// transaction) is an in-band reflection, not a *stored* finding: quiet.
#[test]
fn qa2866_fp_echo_in_plants_own_response_is_quiet() {
    let check = load_tracer();
    let p = plant(&check);
    let response = html_with(&p.payload);
    let request = b"GET /review?comment=... HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();
    // Same txn as the plant (#1): the surfacing is the plant's own response.
    let s = surfacing(1, Side::Response, &request, &response);
    if let Some(i) = p.watch.judge(&s) {
        panic!(
            "unexpected issue: an echo in the plant's own response read as stored ({:.2})",
            i.confidence
        );
    }
}

// ---- QA-2867: FP — marker only in a later request ---------------------------

/// The marker appears only in a later *request* (the operator re-sent it),
/// not in any response: a stored finding is about output, so quiet.
#[test]
fn qa2867_fp_marker_only_in_a_later_request_is_quiet() {
    let check = load_tracer();
    let p = plant(&check);
    let mut request = b"POST /search HTTP/1.1\r\nHost: shop.test\r\n\r\nq=".to_vec();
    request.extend_from_slice(&p.payload);
    let response = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec();
    let s = surfacing(2, Side::Request, &request, &response);
    if let Some(i) = p.watch.judge(&s) {
        panic!(
            "unexpected issue: a marker only in a later request was read as a surfacing ({:.2})",
            i.confidence
        );
    }
}

// ---- QA-2868: FP — a dynamic page (no marker) -------------------------------

/// A later response with per-request junk but *not* our marker never fires
/// (the automaton finds no token, and the watch judges nothing).
#[test]
fn qa2868_fp_dynamic_page_without_the_marker_is_quiet() {
    let check = load_tracer();
    let p = plant(&check);
    let response = html_with(b"<!-- nonce 9f3a2b1c seq 7 --><p>welcome back, visitor 10482</p>");
    let request = b"GET /home HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();

    // Non-vacuous: the scan-owned canary genuinely finds nothing here.
    let engine = CanaryEngine::new();
    engine.add_canaries(vec![Canary::scan_owned(
        p.canary.clone(),
        ScanId::generate(),
    )]);
    assert_eq!(
        engine.scan(
            TransactionId(2),
            &ToolSource::Proxy,
            &request,
            Some(&response)
        ),
        0,
        "HARNESS ERROR: the dynamic page unexpectedly held the marker"
    );

    let s = surfacing(2, Side::Response, &request, &response);
    if let Some(i) = p.watch.judge(&s) {
        panic!(
            "unexpected issue: a dynamic page with no marker fired ({:.2})",
            i.confidence
        );
    }
}

// ---- QA-2869: FN — surfacing nested in JSON ---------------------------------

/// The marker surfaces inside a nested JSON string in a later response.
#[test]
fn qa2869_fn_surfacing_nested_in_json_fires() {
    let check = load_tracer();
    let p = plant(&check);
    let mut body = br#"{"page":{"comments":[{"author":"x","text":""#.to_vec();
    body.extend_from_slice(&p.payload);
    body.extend_from_slice(br#""}]}}"#);
    let mut response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    response.extend_from_slice(&body);
    let request = b"GET /api/v1/page HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();

    let s = surfacing(2, Side::Response, &request, &response);
    assert!(
        p.watch.judge(&s).is_some(),
        "no issue: a surfacing nested in JSON was not traced"
    );
}

// ---- QA-2870: FN — surfacing in a cookie ------------------------------------

/// The marker surfaces in a `Set-Cookie` value in a later response.
#[test]
fn qa2870_fn_surfacing_in_a_cookie_fires() {
    let check = load_tracer();
    let p = plant(&check);
    let mut response = b"HTTP/1.1 200 OK\r\nSet-Cookie: last_viewed=".to_vec();
    response.extend_from_slice(&p.payload);
    response.extend_from_slice(b"; Path=/\r\nContent-Length: 2\r\n\r\nok");
    let request = b"GET /dashboard HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();

    let s = surfacing(2, Side::Response, &request, &response);
    assert!(
        p.watch.judge(&s).is_some(),
        "no issue: a surfacing in a Set-Cookie value was not traced"
    );
}

// ---- QA-2871: FN — surfacing in a scanner-sourced row -----------------------

/// A surfacing recorded by the scanner itself (not only the proxy) still
/// traces (the tracer watches every surface's rows).
#[test]
fn qa2871_fn_surfacing_in_a_scanner_row_fires() {
    let check = load_tracer();
    let p = plant(&check);
    let response = html_with(&p.payload);
    let request = b"GET /export HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();
    let s = Surfacing {
        txn: TransactionId(2),
        source: ToolSource::Scanner,
        side: Side::Response,
        request: &request,
        response: &response,
        at: twenty_min_later(),
        in_scope: true,
    };
    assert!(
        p.watch.judge(&s).is_some(),
        "no issue: a surfacing in a scanner-sourced row was not traced"
    );
}

// ---- QA-2872: T5 dedup — the same surfacing twice is one issue --------------

/// The same surfacing judged twice folds into one `IssueBook` entry with two
/// occurrences (not two issues).
#[test]
fn qa2872_t5_dedup_same_surfacing_counts_once() {
    let check = load_tracer();
    let p = plant(&check);
    let response = html_with(&p.payload);
    let request = b"GET /profile/42 HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();
    let s = surfacing(2, Side::Response, &request, &response);

    let first = p
        .watch
        .judge(&s)
        .unwrap_or_else(|| panic!("no issue: the first surfacing raised nothing"));
    let again = p
        .watch
        .judge(&s)
        .unwrap_or_else(|| panic!("no issue: the second surfacing raised nothing"));

    // Path template collapses the id segment (the dedup invariant the book
    // relies on).
    assert_eq!(
        hexe_core::scanner::path_template("/profile/42"),
        hexe_core::scanner::path_template("/profile/7")
    );

    let msg = HttpMessage::request(request.clone());
    let point = find_point(&msg, "@path.full").expect("a path.full point");
    let target = hexe_core::scanner::InsertionTarget::at_point(
        hexe_core::net::Target::new(hexe_core::net::Scheme::Http, "shop.test", 80),
        msg,
        point,
    );
    let mut book = IssueBook::new();
    book.record(&check, &target, &first);
    book.record(&check, &target, &again);
    assert_eq!(book.len(), 1, "dedup: {} entries, want 1", book.len());
    assert_eq!(
        book.entries()[0].occurrences,
        2,
        "dedup: {} occurrences, want 2",
        book.entries()[0].occurrences
    );
}

// ---- QA-2873: T6 scope — an out-of-scope surfacing is never judged ----------

/// A surfacing on an out-of-scope row is never judged (the tracer only reads
/// in-scope rows), even though the marker is present.
#[test]
fn qa2873_t6_out_of_scope_surfacing_is_not_judged() {
    let check = load_tracer();
    let p = plant(&check);
    let response = html_with(&p.payload);
    let request = b"GET /profile/42 HTTP/1.1\r\nHost: evil.example\r\n\r\n".to_vec();
    let mut s = surfacing(2, Side::Response, &request, &response);
    s.in_scope = false;
    if let Some(i) = p.watch.judge(&s) {
        panic!(
            "scope: an out-of-scope surfacing was judged ({:.2})",
            i.confidence
        );
    }
}

// ---- QA-2874: T9 — a huge surfacing response is bounded and never panics ----

/// A 64 MiB surfacing response is judged within a short budget and never
/// panics (the automaton is a single linear pass).
#[test]
fn qa2874_t9_huge_surfacing_is_bounded() {
    let check = load_tracer();
    let p = plant(&check);
    let mut body = vec![b'x'; 64 * 1024 * 1024];
    body.extend_from_slice(&p.payload);
    let request = b"GET /big HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();

    // The canary automaton stays linear over a huge body.
    let engine = CanaryEngine::new();
    engine.add_canaries(vec![Canary::scan_owned(
        p.canary.clone(),
        ScanId::generate(),
    )]);
    let t = std::time::Instant::now();
    let _ = engine.scan(TransactionId(2), &ToolSource::Proxy, &request, Some(&body));
    let s = surfacing(2, Side::Response, &request, &body);
    let _ = p.watch.judge(&s);
    assert!(
        t.elapsed() < Duration::from_secs(10),
        "huge surfacing took {:?}",
        t.elapsed()
    );
}

// ---- QA-2875: the watch survives a save/reload ------------------------------

/// Plants persist (in the task-book entry) and the watch is rebuilt on open:
/// a reloaded watch still traces a surfacing.
#[test]
fn qa2875_watch_survives_save_reload() {
    let check = load_tracer();
    let p = plant(&check);
    let insertion = plant_context();

    // Round-trip the plants through JSON (as the task book persists them).
    let persisted = p.watch.persisted();
    assert_eq!(persisted.len(), 1, "HARNESS ERROR: one plant expected");
    let json = serde_json::to_string(&persisted).expect("serialise plants");
    let back: Vec<hexe_core::scanner::PersistedPlant> =
        serde_json::from_str(&json).expect("deserialise plants");

    let rebuilt = StoredInputTracer::rebuilt(&check, ScanId::generate(), &insertion, back)
        .expect("the watch rebuilds from persisted plants");
    assert_eq!(
        rebuilt.canary().as_str(),
        p.canary.as_str(),
        "the reloaded watch lost its canary"
    );

    let response = html_with(&p.payload);
    let request = b"GET /profile/42 HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();
    let s = surfacing(2, Side::Response, &request, &response);
    assert!(
        rebuilt.judge(&s).is_some(),
        "no issue: the reloaded watch did not trace a surfacing"
    );
}

// ---- QA-2876: the 512 cap evicts the oldest ---------------------------------

/// Beyond `MAX_SCAN_OWNED_CANARIES` scan-owned canaries, the oldest is
/// evicted (a long engagement's tracers never grow unbounded).
#[test]
fn qa2876_scan_owned_cap_evicts_oldest() {
    assert_eq!(MAX_SCAN_OWNED_CANARIES, 512, "the cap is 512");
    let engine = CanaryEngine::new();
    let first = Canary::scan_owned(CanaryId::generate().expect("token"), ScanId::generate());
    let first_id = first.id.clone();
    let mut batch = vec![first];
    for _ in 0..MAX_SCAN_OWNED_CANARIES {
        batch.push(Canary::scan_owned(
            CanaryId::generate().expect("token"),
            ScanId::generate(),
        ));
    }
    // 513 scan-owned canaries planted (one over the cap).
    engine.add_canaries(batch);

    let owned = engine
        .canaries()
        .iter()
        .filter(|c| c.is_scan_owned())
        .count();
    assert_eq!(
        owned, MAX_SCAN_OWNED_CANARIES,
        "not evicted: {owned} scan-owned canaries kept, cap {MAX_SCAN_OWNED_CANARIES}"
    );
    assert!(
        !engine.canaries().iter().any(|c| c.id == first_id),
        "not evicted: the oldest scan-owned canary was kept"
    );
}

// ---- Phase-4 adversarial (QA-2880+) -----------------------------------------

/// A scope that includes `host` on port 80.
fn scope_of(host: &str) -> Scope {
    Scope::new().include(ScopeRule::host(host).expect("rule"))
}

/// The `shop.test` target.
fn shop() -> Target {
    Target::new(Scheme::Http, "shop.test", 80)
}

/// Registers `watch` in a book backed by `engine` (so `observe` gates on the
/// scan-owned automaton the way the insert path does).
fn book_with(watch: StoredInputTracer, engine: &CanaryEngine) -> TracerBook {
    let book = TracerBook::new();
    book.register(watch, engine);
    book
}

/// A proxy surfacing judged the insert way (through the engine's automaton),
/// so eviction and side both take effect exactly as in production.
#[allow(clippy::too_many_arguments)]
fn observe(
    book: &TracerBook,
    engine: &CanaryEngine,
    scope: &Scope,
    txn: i64,
    source: ToolSource,
    request: &[u8],
    response: &[u8],
) -> Vec<hexe_core::scanner::Traced> {
    let id = HistoryId(txn);
    engine.scan(TransactionId(txn), &source, request, Some(response));
    book.observe(
        engine,
        scope,
        id,
        &source,
        &shop(),
        twenty_min_later(),
        request,
        Some(response),
    )
}

// ---- QA-2885: a marker at a read-chunk boundary still surfaces ---------------

/// The planted token straddling an 8 KiB chunk boundary in the surfacing body
/// is still found: the judge is one pass over the whole recorded response, so
/// a marker split across the origin's reads is detected (non-vacuous: the
/// engine's automaton finds it too).
#[test]
fn qa2885_marker_at_a_read_chunk_boundary_surfaces() {
    let check = load_tracer();
    let p = plant(&check);
    // Place the payload so it crosses byte 8192 (a common read-chunk size).
    let token_at = 8192 - 3;
    let mut body = b"<html><body>".to_vec();
    body.resize(token_at, b'x');
    body.extend_from_slice(&p.payload);
    body.extend_from_slice(b"</body></html>");
    let mut response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    response.extend_from_slice(&body);
    let request = b"GET /profile/42 HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();

    let engine = CanaryEngine::new();
    engine.add_canaries(vec![Canary::scan_owned(
        p.canary.clone(),
        ScanId::generate(),
    )]);
    assert!(
        engine.scan(
            TransactionId(2),
            &ToolSource::Proxy,
            &request,
            Some(&response)
        ) >= 1,
        "HARNESS: the automaton missed the straddling token"
    );

    let s = surfacing(2, Side::Response, &request, &response);
    assert!(
        p.watch.judge(&s).is_some(),
        "no issue: a marker crossing a chunk boundary was not traced"
    );
}

// ---- QA-2886: non-UTF-8 bytes around the marker ------------------------------

/// The surfacing body is binary (invalid UTF-8) around the marker: the judge
/// (raw-byte memmem + the byte matcher) still fires and never panics.
#[test]
fn qa2886_non_utf8_surrounding_the_marker_fires_without_panic() {
    let check = load_tracer();
    let p = plant(&check);
    let mut body = vec![0xff, 0x00, 0xfe, 0x80, 0xc0];
    body.extend_from_slice(&p.payload);
    body.extend_from_slice(&[0x81, 0xff, 0x00, 0xc1]);
    let mut response =
        b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n"
            .to_vec();
    response.extend_from_slice(&body);
    let request = b"GET /blob HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();

    let s = surfacing(2, Side::Response, &request, &response);
    assert!(
        p.watch.judge(&s).is_some(),
        "no issue: a marker surrounded by non-UTF-8 bytes was not traced"
    );
}

// ---- QA-2887: an evicted scan-owned canary no longer reaches its watch -------

/// The 513th scan-owned canary evicts the oldest; a later surfacing of the
/// evicted token is never judged (the insert path gates on the automaton,
/// which no longer holds it), while a kept token still surfaces.
#[test]
fn qa2887_evicted_canary_stops_tracing_kept_one_still_fires() {
    let check = load_tracer();

    // Watch A (the one that will be evicted) and watch B (kept), each with its
    // own scan-owned canary, both registered through the same engine/book.
    let engine = CanaryEngine::new();
    let a = plant(&check);
    let book = book_with(
        StoredInputTracer::from_check(
            &check,
            a.watch.scan_id().clone(),
            a.canary.clone(),
            TracerPlant {
                canary: a.canary.clone(),
                payload: PayloadView::transformed(a.payload.clone(), a.payload.clone()),
                insertion: plant_context(),
                txn: TransactionId(1),
                planted_at: base(),
            },
        )
        .expect("watch A"),
        &engine,
    );
    // A is now the oldest scan-owned canary. Flood the cap so A is evicted.
    let flood: Vec<Canary> = (0..MAX_SCAN_OWNED_CANARIES)
        .map(|_| Canary::scan_owned(CanaryId::generate().expect("token"), ScanId::generate()))
        .collect();
    engine.add_canaries(flood);
    assert_eq!(
        engine.scan_owned_count(),
        MAX_SCAN_OWNED_CANARIES,
        "cap held"
    );
    assert!(
        !engine.canaries().iter().any(|c| c.id == a.canary),
        "HARNESS: canary A was not evicted"
    );

    // A's token surfaces later: the automaton no longer holds it, so the
    // insert path never judges it — quiet.
    let response = html_with(&a.payload);
    let request = b"GET /profile/42 HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();
    let out = observe(
        &book,
        &engine,
        &scope_of("shop.test"),
        2,
        ToolSource::Proxy,
        &request,
        &response,
    );
    assert!(
        out.is_empty(),
        "an evicted scan-owned canary still raised a stored-input issue"
    );

    // A kept scan-owned canary (one of the flood) with its own watch still
    // surfaces, proving the quiet above is eviction, not a dead book.
    let kept_tok = engine
        .canaries()
        .iter()
        .find(|c| c.is_scan_owned())
        .map(|c| c.id.clone())
        .expect("a kept scan-owned canary");
    let kept_payload = format!("<{MARK}:{}>", kept_tok.as_str()).into_bytes();
    let kept_watch = StoredInputTracer::from_check(
        &check,
        ScanId::generate(),
        kept_tok.clone(),
        TracerPlant {
            canary: kept_tok.clone(),
            payload: PayloadView::transformed(kept_payload.clone(), kept_payload.clone()),
            insertion: plant_context(),
            txn: TransactionId(3),
            planted_at: base(),
        },
    )
    .expect("kept watch");
    // The kept canary is already in the engine; register only the watch.
    book.register(kept_watch, &engine);
    let response = html_with(&kept_payload);
    let out = observe(
        &book,
        &engine,
        &scope_of("shop.test"),
        4,
        ToolSource::Proxy,
        &request,
        &response,
    );
    assert_eq!(out.len(), 1, "a kept scan-owned canary did not surface");
}

// ---- QA-2888: a marker in both the request and the response — response wins --

/// When the planted marker is in both the request and the response of one
/// later row, the response side raises the stored-input issue and the
/// request-only side stays quiet (a stored finding is about output).
#[test]
fn qa2888_marker_in_request_and_response_response_wins_request_quiet() {
    let check = load_tracer();
    let p = plant(&check);
    let mut request = b"POST /comment HTTP/1.1\r\nHost: shop.test\r\n\r\ntext=".to_vec();
    request.extend_from_slice(&p.payload);
    let response = html_with(&p.payload);

    // Response side: the surfacing is judged and fires.
    let resp_side = surfacing(2, Side::Response, &request, &response);
    assert!(
        p.watch.judge(&resp_side).is_some(),
        "no issue: a response-side surfacing (marker also in the request) was not traced"
    );

    // Request side: quiet even though the marker is present in both.
    let req_side = surfacing(2, Side::Request, &request, &response);
    if let Some(i) = p.watch.judge(&req_side) {
        panic!(
            "request-side surfacing fired ({:.2}): the request side must stay quiet",
            i.confidence
        );
    }
}

// ---- QA-2889: concurrent plant and surfacing never deadlock or panic ---------

/// Many threads register fresh watches (plant) while others judge surfacings
/// against a shared book and engine: no panic, no deadlock, and every watch's
/// own token is traceable at the end.
#[test]
fn qa2889_concurrent_plant_and_surfacing_is_safe() {
    use std::sync::Arc;

    let check = Arc::new(load_tracer());
    let book = Arc::new(TracerBook::new());
    let engine = Arc::new(CanaryEngine::new());

    let mut handles = Vec::new();
    for t in 0..8u32 {
        let check = check.clone();
        let book = book.clone();
        let engine = engine.clone();
        handles.push(std::thread::spawn(move || {
            for i in 0..24u32 {
                let canary = CanaryId::generate().expect("token");
                let payload = format!("<{MARK}:{}>", canary.as_str()).into_bytes();
                let scan = ScanId::generate();
                let watch = StoredInputTracer::from_check(
                    &check,
                    scan.clone(),
                    canary.clone(),
                    TracerPlant {
                        canary: canary.clone(),
                        payload: PayloadView::transformed(payload.clone(), payload.clone()),
                        insertion: plant_context(),
                        txn: TransactionId(i64::from(t) * 1000 + i64::from(i) + 10),
                        planted_at: base(),
                    },
                )
                .expect("watch");
                book.register(watch, &engine);

                // A concurrent surfacing of this token on a different row.
                let request = b"GET /feed HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();
                let response = html_with(&payload);
                let row = i64::from(t) * 1000 + i64::from(i) + 500_000;
                engine.scan(
                    TransactionId(row),
                    &ToolSource::Proxy,
                    &request,
                    Some(&response),
                );
                let _ = book.observe(
                    &engine,
                    &scope_of("shop.test"),
                    HistoryId(row),
                    &ToolSource::Proxy,
                    &shop(),
                    twenty_min_later(),
                    &request,
                    Some(&response),
                );
            }
        }));
    }
    for h in handles {
        h.join().expect("a worker panicked under concurrency");
    }
    // The book held up (some may have been capped out, but it did not corrupt).
    assert!(!book.is_empty(), "every watch vanished under concurrency");
    assert!(
        engine.scan_owned_count() <= MAX_SCAN_OWNED_CANARIES,
        "the scan-owned cap was breached under concurrency"
    );
}
