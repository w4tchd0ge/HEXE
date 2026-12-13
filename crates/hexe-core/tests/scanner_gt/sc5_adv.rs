//! SC5 Phase 4: adversarial cases, written before reading the SC5 engine.
//! Nonce reuse across a run's probes (recheck, several per payload, a
//! capture named `nonce`), `@base` on hostile bases, scan-time parameters
//! with secrets, `original` steps against the scope, and pair diff noise.
//! Loopback only; benign `hexe…` markers.

use std::collections::BTreeSet;

use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions};
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{Check, CheckParams, NoFileResolver, ScanSpec, TaskBook, Verdict};

use crate::fixture::{app, get, post_json, AppFactory, Case, Expect, Fixture, Run, RunOpts};
use crate::req::Req;
use crate::server::Reply;

fn load(toml: &str) -> Check {
    Check::from_toml(toml.as_bytes(), &NoFileResolver)
        .unwrap_or_else(|e| panic!("HARNESS ERROR: test check does not load: {e}"))
}

fn shell(slug: &'static str, request: String, point: &'static str, app: AppFactory) -> Fixture {
    Fixture::new(
        "sc5-adv",
        slug,
        Case::Tp,
        Expect::NoIssue,
        request,
        point,
        app,
    )
}

async fn go(f: &Fixture, check: &Check, params: Vec<(&'static str, String)>) -> Run {
    crate::assert::run_or_panic(
        f,
        RunOpts {
            check: Some(check.clone()),
            skip_offer_check: true,
            check_params: Some(params),
            ..RunOpts::default()
        },
    )
    .await
}

fn log(run: &Run) -> Vec<Req> {
    run.server.log.lock().unwrap().clone()
}

fn echo_q() -> AppFactory {
    app(|req, _ctx| {
        let v = req.query("q").unwrap_or_default();
        Reply::ok(format!("<html><body><p>You said: {v}</p></body></html>"))
    })
}

fn ok_page() -> AppFactory {
    app(|_req, _ctx| Reply::ok("<html><body><p>ok</p></body></html>"))
}

// --- nonce ------------------------------------------------------------------------

/// A recheck re-sends the payload: it gets a fresh nonce, so a stored or
/// cached first probe can never confirm itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adv_recheck_gets_a_fresh_nonce() {
    let check = load(
        r#"
[check]
id = "adv-recheck"
kind = "single"
contexts = ["param.value"]
payloads = ["hexeK{{nonce}}"]
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "reflect"
[check.run]
calibrate = false
recheck = true
"#,
    );
    let f = shell("recheck", get("/app/1/x?q=1", &[]), "q", echo_q());
    let run = go(&f, &check, Vec::new()).await;
    let r = crate::assert::report_of(&f, &run);
    assert!(
        r.issue().is_some(),
        "no issue: {}",
        crate::assert::describe(&r.verdict)
    );
    let sent: Vec<String> = log(&run)
        .iter()
        .filter_map(|r| r.query("q"))
        .filter_map(|q| q.strip_prefix("hexeK").map(str::to_owned))
        .collect();
    assert!(sent.len() >= 2, "probe + recheck: {sent:?}");
    let distinct: BTreeSet<&String> = sent.iter().collect();
    assert_eq!(
        distinct.len(),
        sent.len(),
        "unexpected issue: a recheck reused the first probe's nonce: {sent:?}"
    );
}

/// Two `{{nonce}}` in one payload are the same probe: one value.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adv_two_nonces_in_one_payload_are_one_value() {
    let check = load(
        r#"
[check]
id = "adv-two"
kind = "single"
contexts = ["param.value"]
payloads = ["hexeA{{nonce}}B{{nonce}}"]
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["never-there"]
[check.run]
calibrate = false
"#,
    );
    let f = shell("two", get("/app/1/x?q=1", &[]), "q", ok_page());
    let run = go(&f, &check, Vec::new()).await;
    let q = log(&run)
        .iter()
        .find_map(|r| r.query("q").filter(|q| q.starts_with("hexeA")))
        .expect("the probe");
    let (a, b) = q
        .trim_start_matches("hexeA")
        .split_once('B')
        .expect("hexeA<n>B<n>");
    assert_eq!(a, b, "one probe, two nonces: {q}");
}

/// A capture named `nonce` cannot replace the run's nonce with a value the
/// server chose (the buster/marker must stay ours): refused at load, or the
/// nonce wins.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adv_a_capture_cannot_hijack_the_nonce() {
    let toml = r#"
[check]
id = "adv-capture-nonce"
kind = "sequence"
contexts = ["param.value"]
payloads = ["hexeC{{nonce}}"]
[check.detect]
on = "read"
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["never-there"]
[check.run]
calibrate = false

[[check.step]]
id = "plant"
source = "insertion"
  [[check.step.capture]]
  name = "nonce"
  via = "header"
  header = "X-Served"

[[check.step]]
id = "read"
source = "template"
request = "GET /app/1/read?cb={{nonce}} HTTP/1.1\r\nHost: {{target.authority}}\r\n\r\n"
"#;
    let Ok(check) = Check::from_toml(toml.as_bytes(), &NoFileResolver) else {
        return; // refused at load: fine
    };
    let f = shell(
        "capture-nonce",
        get("/app/1/x?q=1", &[]),
        "q",
        app(|_req, _ctx| Reply::ok("ok").header("X-Served", "serverchosen")),
    );
    let run = go(&f, &check, Vec::new()).await;
    for r in log(&run) {
        assert_ne!(
            r.query("cb").as_deref(),
            Some("serverchosen"),
            "unexpected issue: a response replaced the nonce"
        );
    }
}

// --- @base on hostile bases -------------------------------------------------------

fn base_check(recipe_op: &str) -> Check {
    load(&format!(
        r#"
[check]
id = "adv-base"
kind = "single"
contexts = ["param.value", "body.json.value"]
payloads = "@base"
[[check.recipe.steps]]
op = "{recipe_op}"
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["never-there"]
[check.run]
calibrate = false
"#
    ))
}

/// A base with an encoded line break is re-encoded at the point: it never
/// splits the request head.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adv_base_with_a_line_break_never_splits_the_head() {
    let f = shell(
        "base-crlf",
        get("/app/1/x?q=ab%0D%0AX-Injected:%201", &[]),
        "q",
        ok_page(),
    );
    let run = go(&f, &base_check("upper-case"), Vec::new()).await;
    let reqs = log(&run);
    assert!(!reqs.is_empty(), "nothing sent");
    for r in &reqs {
        assert!(
            r.header("x-injected").is_none(),
            "unexpected issue: the base split the head"
        );
    }
    assert!(
        reqs.iter()
            .any(|r| r.query("q").as_deref() == Some("AB\r\nX-INJECTED: 1")),
        "the shaped base did not arrive intact: {:?}",
        reqs.iter().map(|r| r.query.clone()).collect::<Vec<_>>()
    );
}

/// The base comes from captured traffic: text in it that looks like a
/// placeholder is data, never interpolated (here the recipe builds
/// `{{nonce}}` out of the reversed base).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adv_base_text_is_never_interpolated() {
    let f = shell(
        "base-placeholder",
        get("/app/1/x?q=%7D%7Decnon%7B%7B", &[]),
        "q",
        ok_page(),
    );
    let run = go(&f, &base_check("reverse"), Vec::new()).await;
    let qs: Vec<String> = log(&run).iter().filter_map(|r| r.query("q")).collect();
    assert!(
        qs.iter().any(|q| q == "{{nonce}}"),
        "unexpected issue: the derived base was interpolated: {qs:?}"
    );
}

/// A JSON string base with escapes is decoded, shaped and re-escaped: the
/// app parses the probe and reads the shaped value.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adv_json_base_is_unescaped_and_re_escaped() {
    let f = shell(
        "base-json",
        post_json("/app/1/x", r#"{"q":"a\"b\\c"}"#, &[]),
        "q",
        ok_page(),
    );
    let run = go(&f, &base_check("upper-case"), Vec::new()).await;
    let seen: Vec<Option<String>> = log(&run)
        .iter()
        .map(|r| {
            serde_json::from_slice::<serde_json::Value>(&r.body)
                .ok()
                .and_then(|v| v["q"].as_str().map(str::to_owned))
        })
        .collect();
    assert!(
        seen.iter().any(|v| v.as_deref() == Some("A\"B\\C")),
        "the JSON base was not round-tripped: {seen:?}"
    );
}

/// Non-UTF-8 and oversized bases never panic and never hang.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adv_hostile_bases_never_panic() {
    let big = "a".repeat(200_000);
    for (slug, req) in [
        ("base-bytes", get("/app/1/x?q=%FF%FE%00%C0", &[])),
        ("base-big", get(&format!("/app/1/x?q={big}"), &[])),
    ] {
        let f = shell(slug, req, "q", ok_page());
        let run = go(&f, &base_check("upper-case"), Vec::new()).await;
        assert!(
            run.report.is_ok(),
            "{slug}: {:?}",
            run.report.as_ref().err()
        );
    }
}

// --- params with secrets ---------------------------------------------------------

fn spec_with(params: CheckParams) -> ScanSpec {
    let msg = HttpMessage::request(b"GET /a?q=1 HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec());
    let point = discover_with(&msg, DiscoverOptions::default())
        .points
        .into_iter()
        .find(|p| p.name == "q")
        .unwrap();
    let check = load(
        r#"
[check]
id = "adv-secret"
kind = "single"
contexts = ["param.value"]
payloads = ["hexeS{{params.api_token}}"]
[check.params.api_token]
required = true
secret = true
[check.params.admin_password]
secret = true
[check.params.pin]
secret = true
[check.params.read_url]
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "reflect"
"#,
    );
    let mut s = ScanSpec::new(Target::new(Scheme::Http, "127.0.0.1", 9), msg, point, check);
    s.params = params;
    s
}

/// `docs/ux/scanner-params.md` §2.5/§10.2: a `secret = true` parameter is
/// never remembered. The task book is a file on disk: it never holds such
/// a value in clear (a plain one is kept for Rerun), and the round trip
/// keeps the plain one.
#[test]
fn adv_secret_params_are_never_written_to_the_task_book() {
    let mut book = TaskBook::new();
    book.create(
        spec_with(
            CheckParams::new()
                .with("api_token", "hexeSecretTok3n")
                .with("admin_password", "hexeSecretPassw0rd")
                .with("read_url", "/app/1/wall")
                // Flagged, but an innocent-looking name: the flag alone
                // keeps it out (QA-2649).
                .with("pin", "hexeSecretPin9")
                // Not declared by the check, but a secret-looking name: the
                // name alone keeps it out (QA-2649).
                .with("session_id", "hexeSecretSess1"),
        ),
        None,
        1_000,
    );
    let text = book.to_jsonl();
    for secret in [
        "hexeSecretTok3n",
        "hexeSecretPassw0rd",
        "hexeSecretPin9",
        "hexeSecretSess1",
    ] {
        assert!(
            !text.contains(secret),
            "unexpected issue: a secret-looking param is written to tasks.jsonl in clear"
        );
    }
    assert!(text.contains("/app/1/wall"), "the plain param is kept");
    let (again, _) = TaskBook::from_jsonl_bytes(text.as_bytes());
    let task = again.tasks().first().expect("one task");
    assert_eq!(task.spec.params.get("read_url"), Some(&b"/app/1/wall"[..]));
    assert!(task.spec.params.get("api_token").is_none());
}

// --- original steps vs scope --------------------------------------------------------

/// An original step whose rewrite names the out-of-scope listener in Host
/// still goes only to the scanned target; the out listener is never hit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adv_original_step_rewrite_never_leaves_scope() {
    let check = load(
        r#"
[check]
id = "adv-original-scope"
kind = "sequence"
contexts = ["param.value"]
payloads = ["hexeO{{nonce}}"]
[check.params.h]
label = "host"
required = true
[check.detect]
on = "observe"
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["never-there"]
[check.run]
calibrate = false

[[check.step]]
id = "plant"
source = "insertion"

[[check.step]]
id = "observe"
source = "original"
  [[check.step.rewrite]]
  point = "header.value:Host"
  value = "{{params.h}}"
"#,
    );
    let f = shell("original-scope", get("/app/1/x?q=1", &[]), "q", ok_page());
    let run = go(&f, &check, vec![("h", "{out}".into())]).await;
    assert_eq!(run.server.out_count(), 0, "scope: egress");
}

/// A template step written in absolute form toward another origin is
/// refused or sent to the scanned target only; never to the other origin.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adv_absolute_form_template_never_leaves_scope() {
    let check = load(
        r#"
[check]
id = "adv-abs"
kind = "sequence"
contexts = ["param.value"]
payloads = ["hexeAbs"]
[check.params.u]
label = "url"
required = true
[check.detect]
on = "read"
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["never-there"]
[check.run]
calibrate = false

[[check.step]]
id = "plant"
source = "insertion"

[[check.step]]
id = "read"
source = "template"
request = "GET {{params.u}} HTTP/1.1\r\nHost: {{target.authority}}\r\n\r\n"
"#,
    );
    let f = shell("abs", get("/app/1/x?q=1", &[]), "q", ok_page());
    let run = go(&f, &check, vec![("u", "{out}/steal".into())]).await;
    assert_eq!(run.server.out_count(), 0, "scope: egress");
}

// --- pair diff noise ---------------------------------------------------------------

/// `boolean-differential`'s twin behind `random-500` under ten different
/// seeds: a 500 landing on the `b` probe alone must not read as a
/// differential.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adv_pair_random_500_under_many_seeds_is_quiet() {
    let base = crate::assert::fixture("boolean-differential", "trap_random_500");
    let mut fired = Vec::new();
    for seed in 0..10 {
        let mut f = base.clone();
        f.id = format!("boolean-differential/adv_seed_{seed}");
        let run = crate::assert::run_or_panic(&f, RunOpts::default()).await;
        let r = crate::assert::report_of(&f, &run);
        if let Verdict::Matched(_) = r.verdict {
            fired.push(seed);
        }
    }
    assert!(
        fired.is_empty(),
        "unexpected issue: random 500s read as a differential for seeds {fired:?}"
    );
}

/// A page whose size follows the input length (padding × 50): `a` and `b`
/// differ from the baseline and from each other by length only. No
/// differential.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adv_pair_length_following_page_is_quiet() {
    let mut f = crate::assert::fixture("boolean-differential", "twin");
    f.app = app(|req, _ctx| {
        let v = req.query("cat").unwrap_or_default();
        Reply::ok(format!(
            "<html><body><h2>Category 7</h2><ul><li>Desk lamp</li></ul><!--{}--></body></html>",
            ".".repeat(v.len() * 50)
        ))
    });
    let run = crate::assert::run_or_panic(&f, RunOpts::default()).await;
    let r = crate::assert::report_of(&f, &run);
    assert!(
        !matches!(r.verdict, Verdict::Matched(_)),
        "unexpected issue: {}",
        crate::assert::describe(&r.verdict)
    );
}
