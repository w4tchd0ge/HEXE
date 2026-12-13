//! SC5 engine tests (plan §3 SC5.a–c, ideas E7–E9), written before the
//! engine: each loads a small custom check, runs it through the same
//! scope-attached runner as the ground truth (`fixture::run`, in-scope
//! listener only), and asserts on what the fixture server received.
//!
//! - SC5.a: `payloads = "@base"` (the point's current value, decoded,
//!   shaped by the recipe, re-encoded); `{{nonce}}` (one fresh value per
//!   probe, shared by that probe's steps, never reused); `[check.params]`
//!   asked at scan time (`{{params.<name>}}`; a run without a required value
//!   is refused before any send; the Apprentice's `run_check` takes them).
//! - SC5.b: `source = "original"` steps (the request under test, re-sent
//!   unmodified, rewrites allowed) and `{{payload.*}}` in template steps at a
//!   point.
//! - SC5.c: `[[check.pair]]` — two shapes judged against each other: `a`
//!   must look like the baseline and `b` must diverge, under `diff`.
//!
//! Every failure names its reason: `unimplemented: …` (the feature does not
//! load or is ignored), `no issue`, `unexpected issue`, `budget`, `scope`.

use std::collections::BTreeSet;

use hexe_core::scanner::{Check, CheckParams, NoFileResolver, PayloadResolver, ScanError, Verdict};

use crate::fixture::{app, get, post_form, AppFactory, Case, Expect, Fixture, Run, RunOpts};
use crate::req::Req;
use crate::server::Reply;

// --- helpers ---------------------------------------------------------------------

/// Loads a custom check or fails naming the unbuilt feature.
fn load(feature: &str, toml: &str) -> Check {
    Check::from_toml(toml.as_bytes(), &NoFileResolver)
        .unwrap_or_else(|e| panic!("unimplemented: {feature} does not load: {e}"))
}

/// A fixture shell for a custom check (`sc5-engine/<slug>`).
fn shell(slug: &'static str, request: String, point: &'static str, app: AppFactory) -> Fixture {
    Fixture::new(
        "sc5-engine",
        slug,
        Case::Tp,
        Expect::NoIssue,
        request,
        point,
        app,
    )
}

/// Runs `check` at the fixture's point with `params`.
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

/// What the in-scope app received, in order.
fn log(run: &Run) -> Vec<Req> {
    run.server.log.lock().unwrap().clone()
}

/// The run's report or a panic naming the scan error.
fn report(run: &Run) -> &hexe_core::scanner::RunReport {
    match &run.report {
        Ok(r) => r,
        Err(e) => panic!("run error: {e}"),
    }
}

/// An app that answers a fixed page and records nothing more than the log.
fn ok_page() -> AppFactory {
    app(|_req, _ctx| Reply::ok("<html><body><p>ok</p></body></html>"))
}

/// An app that echoes query `q` (and form/JSON `text`) raw into the page.
fn echo_q() -> AppFactory {
    app(|req, _ctx| {
        let v = req
            .query("q")
            .or_else(|| req.form("text"))
            .unwrap_or_default();
        Reply::ok(format!("<html><body><p>You said: {v}</p></body></html>"))
    })
}

/// The values after `prefix` in query `q` / form `text` of every logged
/// request (the nonce tail of a `prefix{{nonce}}` payload).
fn tails(reqs: &[Req], prefix: &str) -> Vec<String> {
    reqs.iter()
        .filter_map(|r| r.query("q").or_else(|| r.form("text")))
        .filter_map(|v| v.strip_prefix(prefix).map(str::to_owned))
        .collect()
}

/// A nonce must be a fresh, filled, benign token.
fn assert_nonce_shape(n: &str) {
    assert!(
        !n.contains("{{") && !n.contains("nonce"),
        "unimplemented: the literal `{{{{nonce}}}}` was sent ({n:?})"
    );
    assert!(
        n.len() >= 8 && n.bytes().all(|b| b.is_ascii_alphanumeric()),
        "nonce {n:?}: want ≥ 8 ASCII alphanumerics (survives every encoding)"
    );
}

/// No request carries an unfilled `{{…}}` placeholder.
fn assert_no_literal_placeholder(reqs: &[Req]) {
    for r in reqs {
        let text = String::from_utf8_lossy(&r.raw);
        assert!(
            !text.contains("{{"),
            "unimplemented: a request carries a literal placeholder: {:?}",
            text.lines().next().unwrap_or("")
        );
    }
}

const NEVER: &str = r#"
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["never-there-sc5"]
"#;

// --- SC5.a: @base ---------------------------------------------------------------

fn base_check(recipe: &str, extra_run: &str) -> String {
    format!(
        r#"
[check]
id = "sc5-base"
kind = "single"
contexts = ["param.value", "body.form.value"]
payloads = "@base"
{recipe}
{NEVER}
[check.run]
calibrate = false
{extra_run}
"#
    )
}

const UPPER: &str = "[[check.recipe.steps]]\nop = \"upper-case\"";

/// `@base` is the point's current value shaped by the recipe.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn base_payload_is_the_points_value_shaped_by_the_recipe() {
    let check = load("payloads = \"@base\"", &base_check(UPPER, ""));
    let f = shell("base", get("/app/1/item?q=abc1001", &[]), "q", ok_page());
    let run = go(&f, &check, Vec::new()).await;
    let qs: Vec<String> = log(&run).iter().filter_map(|r| r.query("q")).collect();
    assert!(
        qs.iter().any(|q| q == "ABC1001"),
        "unimplemented: no probe carried the shaped base value; sent {qs:?}"
    );
}

/// `@base` works on the decoded value and is re-encoded for the point (no
/// double encoding).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn base_is_decoded_then_encoded_for_the_point() {
    let check = load("payloads = \"@base\"", &base_check(UPPER, ""));
    let f = shell(
        "base-encoded",
        get("/app/1/item?q=hello%20world", &[]),
        "q",
        ok_page(),
    );
    let run = go(&f, &check, Vec::new()).await;
    let qs: Vec<String> = log(&run).iter().filter_map(|r| r.query("q")).collect();
    assert!(
        qs.iter().any(|q| q == "HELLO WORLD"),
        "unimplemented: the base was not decoded/re-encoded; the app read {qs:?}"
    );
}

/// `@base` is never handed to the `@file` resolver as a file named `base`.
#[test]
fn base_never_reads_a_payload_file() {
    struct Refuse(std::sync::Mutex<Vec<String>>);
    impl PayloadResolver for Refuse {
        fn resolve(&self, reference: &str) -> Result<Vec<Vec<u8>>, String> {
            self.0.lock().unwrap().push(reference.to_owned());
            Err(format!("no file `{reference}`"))
        }
    }
    let r = Refuse(std::sync::Mutex::default());
    let res = Check::from_toml(base_check(UPPER, "").as_bytes(), &r);
    let asked = r.0.lock().unwrap().clone();
    assert!(
        asked.is_empty(),
        "unimplemented: `@base` was resolved as a payload file: {asked:?}"
    );
    assert!(res.is_ok(), "unimplemented: `@base` does not load: {res:?}");
}

/// A derived payload equal to the value it came from is not a probe (it
/// would compare the request with itself): with nothing left to send the
/// run is `NotApplicable` and sends nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn base_equal_to_the_value_is_never_sent() {
    let check = load("payloads = \"@base\"", &base_check(UPPER, ""));
    let f = shell(
        "base-identity",
        get("/app/1/item?q=ABC", &[]),
        "q",
        ok_page(),
    );
    let run = go(&f, &check, Vec::new()).await;
    let r = report(&run);
    assert!(
        matches!(r.verdict, Verdict::NotApplicable { .. }),
        "unimplemented: an identity derivation gave {}",
        crate::assert::describe(&r.verdict)
    );
    assert_eq!(
        run.server.in_count(),
        0,
        "unexpected probe: {:?}",
        log(&run)
    );
}

/// An empty value has nothing to derive from: `NotApplicable`, no send.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn base_of_an_empty_value_is_not_applicable() {
    let check = load("payloads = \"@base\"", &base_check(UPPER, ""));
    let f = shell("base-empty", get("/app/1/item?q=", &[]), "q", ok_page());
    let run = go(&f, &check, Vec::new()).await;
    let r = report(&run);
    assert!(
        matches!(r.verdict, Verdict::NotApplicable { .. }),
        "unimplemented: an empty base gave {}",
        crate::assert::describe(&r.verdict)
    );
    assert_eq!(run.server.in_count(), 0, "unexpected probe");
}

/// `@base` names the payload source only as the whole `payloads` string.
#[test]
fn base_inside_a_list_is_a_plain_string() {
    let toml =
        base_check(UPPER, "").replace("payloads = \"@base\"", "payloads = [\"@base\", \"hexeX\"]");
    // A list keeps `@base` literal: it is a payload string, not the source.
    // The base source itself must load (checked above); this one may load
    // as a plain list, but never as a derived payload.
    if let Ok(c) = Check::from_toml(toml.as_bytes(), &NoFileResolver) {
        assert!(
            c.payloads().iter().any(|p| p.as_slice() == b"@base"),
            "unexpected issue: `@base` inside a list was treated as the source"
        );
    }
    let ok = Check::from_toml(base_check(UPPER, "").as_bytes(), &NoFileResolver);
    assert!(ok.is_ok(), "unimplemented: `@base` does not load: {ok:?}");
}

// --- SC5.a: {{nonce}} -----------------------------------------------------------

fn nonce_single(calibrate: bool) -> String {
    format!(
        r#"
[check]
id = "sc5-nonce"
kind = "single"
contexts = ["param.value"]
payloads = ["hexeNa{{{{nonce}}}}", "hexeNb{{{{nonce}}}}", "hexeNc{{{{nonce}}}}"]
{NEVER}
[check.run]
calibrate = {calibrate}
stop_on_first = false
"#
    )
}

/// Each probe gets its own nonce: filled, benign, all distinct.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nonce_is_unique_per_probe() {
    let check = load("{{nonce}}", &nonce_single(false));
    let f = shell("nonce", get("/app/1/item?q=1", &[]), "q", ok_page());
    let run = go(&f, &check, Vec::new()).await;
    let reqs = log(&run);
    let mut all = Vec::new();
    for p in ["hexeNa", "hexeNb", "hexeNc"] {
        let t = tails(&reqs, p);
        assert_eq!(t.len(), 1, "payload {p}: sent {} times", t.len());
        assert_nonce_shape(&t[0]);
        all.extend(t);
    }
    let distinct: BTreeSet<&String> = all.iter().collect();
    assert_eq!(distinct.len(), all.len(), "a nonce was reused: {all:?}");
}

/// Nonces are never reused across runs of the same check.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nonce_never_repeats_across_runs() {
    let check = load("{{nonce}}", &nonce_single(false));
    let f = shell("nonce-runs", get("/app/1/item?q=1", &[]), "q", ok_page());
    let mut all = Vec::new();
    for _ in 0..3 {
        let run = go(&f, &check, Vec::new()).await;
        for p in ["hexeNa", "hexeNb", "hexeNc"] {
            all.extend(tails(&log(&run), p));
        }
    }
    assert_eq!(all.len(), 9, "sent {all:?}");
    for n in &all {
        assert_nonce_shape(n);
    }
    let distinct: BTreeSet<&String> = all.iter().collect();
    assert_eq!(distinct.len(), 9, "a nonce was reused across runs: {all:?}");
}

/// Calibration requests never carry a literal `{{nonce}}` either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_request_carries_a_literal_nonce() {
    let check = load("{{nonce}}", &nonce_single(true));
    let f = shell("nonce-cal", get("/app/1/item?q=1", &[]), "q", ok_page());
    let run = go(&f, &check, Vec::new()).await;
    let reqs = log(&run);
    assert!(
        reqs.len() >= 4,
        "baseline + controls + probes: {}",
        reqs.len()
    );
    assert_no_literal_placeholder(&reqs);
    for r in &reqs {
        assert!(
            !r.query.contains("%7B%7Bnonce") && !r.query.to_ascii_lowercase().contains("nonce"),
            "unimplemented: an encoded literal nonce was sent: {}",
            r.query
        );
    }
}

/// The matcher judges what was sent: the issue's payload is the filled
/// value (the reflection of `hexeR<nonce>` is found), never `{{nonce}}`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn issue_carries_the_sent_nonce() {
    let toml = r#"
[check]
id = "sc5-nonce-reflect"
kind = "single"
contexts = ["param.value"]
payloads = ["hexeR{{nonce}}"]
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "reflect"
[check.run]
calibrate = false
"#;
    let check = load("{{nonce}}", toml);
    let f = shell("nonce-issue", get("/app/1/item?q=1", &[]), "q", echo_q());
    let run = go(&f, &check, Vec::new()).await;
    let r = report(&run);
    let Some(issue) = r.issue() else {
        panic!("no issue: {}", crate::assert::describe(&r.verdict));
    };
    let sent = tails(&log(&run), "hexeR");
    assert_eq!(sent.len(), 1, "probes: {sent:?}");
    assert_nonce_shape(&sent[0]);
    let t = String::from_utf8_lossy(&issue.payload.transformed).into_owned();
    assert_eq!(
        t,
        format!("hexeR{}", sent[0]),
        "unimplemented: the issue's payload is not what was sent"
    );
}

/// One probe's steps share its nonce (a cache-buster sent twice, a marker
/// planted then looked for), and the next probe gets a new one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nonce_is_shared_by_the_steps_of_one_probe() {
    let toml = r#"
[check]
id = "sc5-nonce-steps"
kind = "sequence"
contexts = ["param.value"]
payloads = ["hexeSa{{nonce}}", "hexeSb{{nonce}}"]
[check.detect]
on = "read"
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["never-there-sc5"]
[check.run]
calibrate = false
stop_on_first = false

[[check.step]]
id = "plant"
source = "insertion"

[[check.step]]
id = "read"
source = "template"
request = "GET /app/1/read?cb={{nonce}} HTTP/1.1\r\nHost: {{target.authority}}\r\n\r\n"
"#;
    let check = load("{{nonce}}", toml);
    let f = shell("nonce-steps", get("/app/1/item?q=1", &[]), "q", ok_page());
    let run = go(&f, &check, Vec::new()).await;
    let reqs = log(&run);
    assert_no_literal_placeholder(&reqs);
    let mut seen = Vec::new();
    for (i, r) in reqs.iter().enumerate() {
        let Some(q) = r.query("q") else { continue };
        let Some(n) = q
            .strip_prefix("hexeSa")
            .or_else(|| q.strip_prefix("hexeSb"))
        else {
            continue;
        };
        assert_nonce_shape(n);
        let next = reqs
            .get(i + 1)
            .unwrap_or_else(|| panic!("no read step after probe {q}"));
        assert_eq!(
            next.query("cb").as_deref(),
            Some(n),
            "unimplemented: the read step did not reuse the probe's nonce"
        );
        seen.push(n.to_owned());
    }
    assert_eq!(seen.len(), 2, "probes: {seen:?}");
    assert_ne!(seen[0], seen[1], "the second probe reused the nonce");
}

// --- SC5.a: [check.params] ------------------------------------------------------

const PARAMS: &str = r#"
[check]
id = "sc5-params"
kind = "sequence"
contexts = ["body.form.value"]
payloads = ["hexeP{{params.marker}}"]
[check.params.read_url]
label = "A page that shows the stored value"
required = true
[check.params.marker]
label = "Marker suffix"
default = "DEF"
[check.detect]
on = "read"
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["never-there-sc5"]
[check.run]
calibrate = false

[[check.step]]
id = "plant"
source = "insertion"

[[check.step]]
id = "read"
source = "template"
request = "GET {{params.read_url}} HTTP/1.1\r\nHost: {{target.authority}}\r\n\r\n"
"#;

fn params_shell(slug: &'static str) -> Fixture {
    shell(
        slug,
        post_form("/app/1/comments", "text=hello", &[]),
        "text",
        ok_page(),
    )
}

/// A check declares its parameters (name, label, required, default) for
/// the params form and the Apprentice; `missing_params` names the required
/// ones a given set leaves empty (a default counts as a value).
#[test]
fn params_are_declared_for_the_form() {
    let check = load("[check.params]", PARAMS);
    let ps = check.params();
    let read = ps
        .iter()
        .find(|p| p.name == "read_url")
        .unwrap_or_else(|| panic!("unimplemented: `read_url` not declared: {ps:?}"));
    assert!(read.required);
    assert_eq!(read.label, "A page that shows the stored value");
    assert_eq!(read.default, None);
    let marker = ps
        .iter()
        .find(|p| p.name == "marker")
        .unwrap_or_else(|| panic!("unimplemented: `marker` not declared: {ps:?}"));
    assert!(!marker.required);
    assert_eq!(marker.default.as_deref(), Some("DEF"));
    assert_eq!(ps.len(), 2, "{ps:?}");
    assert_eq!(check.missing_params(&CheckParams::new()), ["read_url"]);
    assert!(check
        .missing_params(&CheckParams::new().with("read_url", "/app/1/wall"))
        .is_empty());
}

/// Without a required value the run is refused before anything is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_required_param_refuses_before_any_send() {
    let check = load("[check.params]", PARAMS);
    let f = params_shell("params-missing");
    let run = go(&f, &check, Vec::new()).await;
    match &run.report {
        Err(ScanError::MissingParams { check: id, missing }) => {
            assert_eq!(id, "sc5-params");
            assert_eq!(missing, &["read_url".to_owned()]);
        }
        Err(e) => panic!("unimplemented: refused with {e}"),
        Ok(r) => panic!(
            "unimplemented: ran without a required parameter ({}, {} requests)",
            crate::assert::describe(&r.verdict),
            r.requests_sent
        ),
    }
    assert_eq!(run.server.in_count(), 0, "a request was sent");
    assert_eq!(run.server.out_count(), 0, "scope: egress");
}

/// An empty value is no value.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn empty_required_param_refuses_before_any_send() {
    let check = load("[check.params]", PARAMS);
    let f = params_shell("params-empty");
    let run = go(&f, &check, vec![("read_url", String::new())]).await;
    assert!(
        matches!(&run.report, Err(ScanError::MissingParams { .. })),
        "unimplemented: an empty required value ran: {:?}",
        run.report
            .as_ref()
            .map(|r| crate::assert::describe(&r.verdict))
    );
    assert_eq!(run.server.in_count(), 0, "a request was sent");
}

/// Given values reach payloads and template steps; a default fills an
/// omitted optional value, a given value replaces it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn param_values_reach_payloads_and_steps() {
    let check = load("[check.params]", PARAMS);
    let f = params_shell("params-given");
    let run = go(&f, &check, vec![("read_url", "/app/1/wall".into())]).await;
    let reqs = log(&run);
    assert_no_literal_placeholder(&reqs);
    assert!(
        reqs.iter()
            .any(|r| r.method == "GET" && r.path == "/app/1/wall"),
        "unimplemented: the read step did not use `read_url`"
    );
    assert!(
        reqs.iter()
            .any(|r| r.form("text").as_deref() == Some("hexePDEF")),
        "unimplemented: the default `marker` was not used"
    );
    let run = go(
        &f,
        &check,
        vec![("read_url", "/app/1/wall".into()), ("marker", "XYZ".into())],
    )
    .await;
    assert!(
        log(&run)
            .iter()
            .any(|r| r.form("text").as_deref() == Some("hexePXYZ")),
        "unimplemented: the given `marker` did not replace the default"
    );
}

/// A reference to an undeclared parameter is refused at load.
#[test]
fn undeclared_param_reference_is_refused_at_load() {
    let toml = PARAMS.replace("{{params.marker}}", "{{params.nope}}");
    // Not vacuous: the declared form must load.
    let _ = load("[check.params]", PARAMS);
    assert!(
        Check::from_toml(toml.as_bytes(), &NoFileResolver).is_err(),
        "unexpected issue: `{{{{params.nope}}}}` loads without a declaration"
    );
}

/// A parameter value with a line break never splits a request head.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn param_with_a_line_break_never_splits_the_head() {
    let check = load("[check.params]", PARAMS);
    let f = params_shell("params-crlf");
    let run = go(
        &f,
        &check,
        vec![(
            "read_url",
            "/app/1/wall HTTP/1.1\r\nX-Injected: 1\r\n\r\nGET /app/1/smuggled".into(),
        )],
    )
    .await;
    for r in log(&run) {
        assert!(
            r.header("x-injected").is_none() && !r.path.contains("smuggled"),
            "unexpected issue: a parameter split the head: {:?}",
            String::from_utf8_lossy(&r.raw)
        );
    }
    // Not vacuous: the plant step itself must have gone out.
    assert!(
        log(&run)
            .iter()
            .any(|r| r.form("text").is_some_and(|t| t.starts_with("hexeP"))),
        "unimplemented: nothing was sent"
    );
    // QA-2641 (decided): the engine does not refuse the value up front (the
    // form and the Apprentice do); the step it would break is not sent and
    // the run is inconclusive, never a finding.
    if let Ok(r) = &run.report {
        assert!(r.issue().is_none(), "unexpected issue");
    }
}

/// T6 for a parameter: an absolute read URL naming the out-of-scope
/// listener is never contacted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn param_url_out_of_scope_is_never_contacted() {
    let check = load("[check.params]", PARAMS);
    let f = params_shell("params-scope");
    let run = go(&f, &check, vec![("read_url", "{out}/app/1/wall".into())]).await;
    assert_eq!(run.server.out_count(), 0, "scope: egress");
    if let Ok(r) = &run.report {
        assert!(r.issue().is_none(), "unexpected issue");
    }
}

/// The Apprentice must pass the values: `run_check` takes a `params`
/// object of string values.
#[test]
fn apprentice_run_check_takes_params() {
    let def = hexe_core::apprentice::tools::TIER2_TOOLS
        .iter()
        .find(|t| t.name == "run_check")
        .expect("run_check is a Tier-2 tool");
    let schema = (def.schema)();
    let params = &schema["properties"]["params"];
    assert_eq!(
        params["type"], "object",
        "unimplemented: run_check has no `params` object: {schema}"
    );
    assert_eq!(
        params["additionalProperties"]["type"], "string",
        "run_check `params` values must be strings: {params}"
    );
}

// --- SC5.b: source = "original" ---------------------------------------------------

const ORIGINAL: &str = r#"
[check]
id = "sc5-original"
kind = "sequence"
contexts = ["body.form.value", "param.value"]
payloads = ["hexeOrigA", "hexeOrigB"]
[check.detect]
on = "observe"
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["never-there-sc5"]
[check.run]
calibrate = false
stop_on_first = false

[[check.step]]
id = "plant"
source = "insertion"

[[check.step]]
id = "observe"
source = "original"
"#;

/// The original step re-sends the request under test, unmodified, after
/// each probe.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_step_resends_the_request_under_test() {
    let check = load("source = \"original\"", ORIGINAL);
    let f = shell(
        "original",
        post_form("/app/1/comments", "text=hello&author=ann", &[]),
        "text",
        ok_page(),
    );
    let run = go(&f, &check, Vec::new()).await;
    let reqs = log(&run);
    assert_eq!(reqs.len(), 4, "2 payloads × (plant + original): {reqs:?}");
    let template = run.target.template.as_bytes().to_vec();
    for pair in reqs.chunks(2) {
        assert!(
            pair[0]
                .form("text")
                .is_some_and(|t| t.starts_with("hexeOrig")),
            "plant step: {:?}",
            pair[0].form("text")
        );
        assert_eq!(
            pair[1].body, b"text=hello&author=ann",
            "unimplemented: the observe step is not the original body"
        );
        assert_eq!(
            (pair[1].method.as_str(), pair[1].path.as_str()),
            ("POST", "/app/1/comments")
        );
        // The head differs only in what the client must own (Host,
        // framing), never in the line or a header the user wrote.
        let first = String::from_utf8_lossy(&template)
            .lines()
            .next()
            .unwrap_or("")
            .to_owned();
        assert!(
            String::from_utf8_lossy(&pair[1].raw).starts_with(&first),
            "unimplemented: the observe request line is not the original's"
        );
    }
    assert!(report(&run).requests_sent <= 4, "budget");
}

/// Rewrites apply to an original step, and see the probe's `{{nonce}}`
/// (the cache-buster shape: the same buster on the original).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_step_takes_rewrites_with_the_probes_nonce() {
    let toml = r#"
[check]
id = "sc5-original-rewrite"
kind = "sequence"
contexts = ["param.value"]
payloads = ["hexeCb{{nonce}}"]
[check.detect]
on = "observe"
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["never-there-sc5"]
[check.run]
calibrate = false

[[check.step]]
id = "plant"
source = "insertion"

[[check.step]]
id = "observe"
source = "original"
  [[check.step.rewrite]]
  point = "header.append"
  value = "X-Cb: {{nonce}}"
"#;
    let check = load("source = \"original\" + rewrite", toml);
    let f = shell(
        "original-rewrite",
        get("/app/1/home?q=hello", &[]),
        "q",
        ok_page(),
    );
    let run = go(&f, &check, Vec::new()).await;
    let reqs = log(&run);
    assert_eq!(reqs.len(), 2, "{reqs:?}");
    let n = reqs[0]
        .query("q")
        .and_then(|q| q.strip_prefix("hexeCb").map(str::to_owned))
        .expect("the plant probe");
    assert_nonce_shape(&n);
    assert_eq!(
        reqs[1].query("q").as_deref(),
        Some("hello"),
        "the original value"
    );
    assert_eq!(
        reqs[1].header("x-cb").as_deref(),
        Some(n.as_str()),
        "unimplemented: the rewrite on the original did not carry the probe's nonce"
    );
}

/// An original step takes no `request` (it *is* the request under test).
#[test]
fn original_step_with_a_request_is_refused() {
    let _ = load("source = \"original\"", ORIGINAL);
    let toml = ORIGINAL.replace(
        "source = \"original\"",
        "source = \"original\"\nrequest = \"GET / HTTP/1.1\\r\\nHost: x\\r\\n\\r\\n\"",
    );
    let err = Check::from_toml(toml.as_bytes(), &NoFileResolver)
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(
        err.contains("original"),
        "unexpected issue: an original step with a `request` loaded or was refused for \
         another reason: {err:?}"
    );
}

/// The original step does not replace the insertion step: a check still
/// needs exactly one.
#[test]
fn original_without_an_insertion_step_is_refused() {
    let _ = load("source = \"original\"", ORIGINAL);
    let toml = ORIGINAL.replace(
        "id = \"plant\"\nsource = \"insertion\"",
        "id = \"plant\"\nsource = \"original\"",
    );
    let err = Check::from_toml(toml.as_bytes(), &NoFileResolver)
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(
        err.contains("insertion"),
        "unexpected issue: two original steps and no insertion step: {err:?}"
    );
}

/// Original steps count toward `max_requests`; a run cut by the budget is
/// `Inconclusive("budget exhausted")`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn original_steps_count_toward_the_budget() {
    let toml = ORIGINAL
        .replace(
            "payloads = [\"hexeOrigA\", \"hexeOrigB\"]",
            "payloads = [\"hexeOrigA\", \"hexeOrigB\", \"hexeOrigC\"]",
        )
        .replace("calibrate = false", "calibrate = false\nmax_requests = 3");
    let check = load("source = \"original\"", &toml);
    let f = shell(
        "original-budget",
        post_form("/app/1/comments", "text=hello", &[]),
        "text",
        ok_page(),
    );
    let run = go(&f, &check, Vec::new()).await;
    let r = report(&run);
    assert!(
        r.requests_sent <= 3 && run.server.in_count() <= 3,
        "budget: {} sent, {} answered, cap 3",
        r.requests_sent,
        run.server.in_count()
    );
    assert!(
        matches!(&r.verdict, Verdict::Inconclusive { reason } if reason.contains("budget exhausted")),
        "budget: {}",
        crate::assert::describe(&r.verdict)
    );
}

// --- SC5.b: payload.* in template steps -------------------------------------------

fn payload_vars(calibrate: bool, payload: &str) -> String {
    format!(
        r#"
[check]
id = "sc5-payload-vars"
kind = "sequence"
contexts = ["param.value"]
payloads = ["{payload}"]
[[check.recipe.steps]]
op = "upper-case"
[check.detect]
on = "read"
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["never-there-sc5"]
[check.run]
calibrate = {calibrate}

[[check.step]]
id = "plant"
source = "insertion"

[[check.step]]
id = "read"
source = "template"
request = "GET /app/1/echo?t={{{{payload.transformed}}}}&r={{{{payload.raw}}}} HTTP/1.1\r\nHost: {{{{target.authority}}}}\r\n\r\n"
"#
    )
}

/// At a point, a template step reads the current probe's payload.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn payload_vars_fill_template_steps_at_a_point() {
    let check = load("payload.* in templates", &payload_vars(false, "hexePv"));
    let f = shell("payload-vars", get("/app/1/item?q=1", &[]), "q", ok_page());
    let run = go(&f, &check, Vec::new()).await;
    let reqs = log(&run);
    let read = reqs
        .iter()
        .find(|r| r.path == "/app/1/echo")
        .expect("the read step");
    assert_eq!(
        (read.query("t").as_deref(), read.query("r").as_deref()),
        (Some("HEXEPV"), Some("hexePv")),
        "unimplemented: payload vars not filled at a point: {}",
        read.query
    );
}

/// Calibration passes fill `{{payload.*}}` too (empty for the baseline, the
/// control value for a control): never a literal placeholder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn payload_vars_in_calibration_are_never_literal() {
    let check = load("payload.* in templates", &payload_vars(true, "hexePv"));
    let f = shell(
        "payload-vars-cal",
        get("/app/1/item?q=1", &[]),
        "q",
        ok_page(),
    );
    let run = go(&f, &check, Vec::new()).await;
    let reqs = log(&run);
    assert!(reqs.len() >= 6, "3 passes × 2 steps: {}", reqs.len());
    assert_no_literal_placeholder(&reqs);
    for r in &reqs {
        assert!(
            !r.query.contains("%7B%7Bpayload"),
            "unimplemented: an encoded literal placeholder: {}",
            r.query
        );
    }
}

/// A payload with a line break, read into a template step's head, never
/// splits it (the step is refused, never sent half-filled).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn payload_with_a_line_break_never_splits_a_template_head() {
    let check = load(
        "payload.* in templates",
        &payload_vars(false, "a\\r\\nX-Injected: 1"),
    );
    let f = shell("payload-crlf", get("/app/1/item?q=1", &[]), "q", ok_page());
    let run = go(&f, &check, Vec::new()).await;
    let reqs = log(&run);
    for r in &reqs {
        assert!(
            r.header("x-injected").is_none(),
            "unexpected issue: a payload split a template head: {:?}",
            String::from_utf8_lossy(&r.raw)
        );
    }
    assert_no_literal_placeholder(&reqs);
}

// --- SC5.c: [[check.pair]] --------------------------------------------------------

/// A pair check: `a` should behave like the baseline, `b` should diverge.
fn pair_check(pairs: &str) -> String {
    format!(
        r#"
[check]
id = "sc5-pair"
kind = "single"
severity = "high"
contexts = ["param.value"]
{pairs}
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "diff"
  dimensions = ["status", "length", "body_similarity"]
[check.run]
calibrate = true
control_samples = 2
"#
    )
}

const ONE_PAIR: &str = "[[check.pair]]\na = \"7hexeYES\"\nb = \"7hexeNO\"";

/// A list page: `NO` in the value empties it (when `evaluates`); `YES`
/// diverges too when `both`; junk on every response when `dynamic`.
fn pair_app(evaluates: bool, both: bool, inverted: bool, dynamic: bool) -> AppFactory {
    app(move |req, ctx| {
        let v = req.query("cat").unwrap_or_default();
        let empty = (evaluates && v.contains("hexeNO"))
            || (both && v.contains("hexe"))
            || (inverted && v.contains("hexeYES"));
        let inner = if empty {
            "<h2>Category</h2><p>No products found.</p>".to_owned()
        } else {
            "<h2>Category 7</h2><ul><li>Desk lamp</li><li>Reading lamp</li><li>Floor lamp</li></ul>"
                .to_owned()
        };
        if dynamic {
            Reply::ok(crate::apps::dynamic_page(ctx, &inner))
        } else {
            Reply::ok(format!("<html><body>{inner}</body></html>"))
        }
    })
}

fn pair_shell(slug: &'static str, app: AppFactory) -> Fixture {
    shell(slug, get("/app/1/products?cat=7", &[]), "cat", app)
}

/// `a` ≈ baseline and `b` diverges: an issue for the pair, naming `b` and
/// both probes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pair_fires_when_b_diverges_and_a_matches_the_baseline() {
    let check = load("[[check.pair]]", &pair_check(ONE_PAIR));
    let f = pair_shell("pair-tp", pair_app(true, false, false, false));
    let run = go(&f, &check, Vec::new()).await;
    let r = report(&run);
    let Some(issue) = r.issue() else {
        panic!("no issue: {}", crate::assert::describe(&r.verdict));
    };
    assert_eq!(issue.payload.raw, b"7hexeNO", "the issue names the b shape");
    let mut shapes = BTreeSet::new();
    for t in &issue.hit.txns {
        if let Ok(Some(rec)) = run.history.get(hexe_core::history::HistoryId(t.0)).await {
            let text = String::from_utf8_lossy(rec.request.as_bytes()).into_owned();
            for s in ["7hexeYES", "7hexeNO"] {
                if text.contains(s) {
                    shapes.insert(s);
                }
            }
        }
    }
    assert_eq!(
        shapes.len(),
        2,
        "evidence: the issue must name both probes of the pair, named {shapes:?}"
    );
}

/// Junk on every response does not hide a real differential.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pair_fires_through_dynamic_noise() {
    let check = load("[[check.pair]]", &pair_check(ONE_PAIR));
    let f = pair_shell("pair-dynamic", pair_app(true, false, false, true));
    let run = go(&f, &check, Vec::new()).await;
    let r = report(&run);
    assert!(
        r.issue().is_some(),
        "no issue: {}",
        crate::assert::describe(&r.verdict)
    );
}

/// No differential: both shapes equal the baseline; both diverge; the
/// pair inverted (`a` diverges, `b` does not); junk only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pair_without_a_differential_is_quiet() {
    let check = load("[[check.pair]]", &pair_check(ONE_PAIR));
    for (slug, a) in [
        ("pair-equal", pair_app(false, false, false, false)),
        ("pair-both-diverge", pair_app(false, true, false, false)),
        ("pair-inverted", pair_app(false, false, true, false)),
        ("pair-junk", pair_app(false, false, false, true)),
    ] {
        let f = pair_shell(slug, a);
        let run = go(&f, &check, Vec::new()).await;
        let r = report(&run);
        assert!(
            matches!(r.verdict, Verdict::NotMatched),
            "{slug}: unexpected issue or verdict: {}",
            crate::assert::describe(&r.verdict)
        );
        // Not vacuous: both shapes were sent.
        let qs: Vec<String> = log(&run).iter().filter_map(|r| r.query("cat")).collect();
        assert!(
            qs.iter().any(|q| q == "7hexeYES") && qs.iter().any(|q| q == "7hexeNO"),
            "{slug}: unimplemented: the pair was not sent: {qs:?}"
        );
    }
}

/// Each pair costs exactly its two probes (plus calibration).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pair_sends_two_probes_per_pair() {
    let pairs = format!("{ONE_PAIR}\n[[check.pair]]\na = \"7hexeYES2\"\nb = \"7hexeNO2\"");
    let check = load("[[check.pair]]", &pair_check(&pairs));
    let f = pair_shell("pair-count", pair_app(false, false, false, false));
    let run = go(&f, &check, Vec::new()).await;
    let r = report(&run);
    // baseline + 2 controls + 2 × 2 probes.
    assert_eq!(
        r.requests_sent,
        7,
        "{}",
        crate::assert::describe(&r.verdict)
    );
    let qs: Vec<String> = log(&run).iter().filter_map(|r| r.query("cat")).collect();
    for s in ["7hexeYES", "7hexeNO", "7hexeYES2", "7hexeNO2"] {
        assert_eq!(
            qs.iter().filter(|q| *q == s).count(),
            1,
            "unimplemented: {s} sent {} times: {qs:?}",
            qs.iter().filter(|q| *q == s).count()
        );
    }
}

/// A pair cut in half by the budget is never judged on one shape:
/// `Inconclusive("budget exhausted")`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pair_cut_by_the_budget_is_inconclusive() {
    let toml = pair_check(ONE_PAIR).replace(
        "control_samples = 2",
        "control_samples = 2\nmax_requests = 4",
    );
    let check = load("[[check.pair]]", &toml);
    let f = pair_shell("pair-budget", pair_app(true, false, false, false));
    let run = go(&f, &check, Vec::new()).await;
    let r = report(&run);
    assert!(r.requests_sent <= 4, "budget: {} sent", r.requests_sent);
    assert!(
        matches!(&r.verdict, Verdict::Inconclusive { reason } if reason.contains("budget exhausted")),
        "unimplemented: {}",
        crate::assert::describe(&r.verdict)
    );
}

/// Load-time rules: pairs and payloads are one or the other; a pair needs
/// two different, non-empty shapes.
#[test]
fn pair_load_rules() {
    let _ = load("[[check.pair]]", &pair_check(ONE_PAIR));
    for (why, pairs) in [
        (
            "pairs and payloads together",
            format!("payloads = [\"hexeX\"]\n{ONE_PAIR}"),
        ),
        (
            "equal shapes",
            "[[check.pair]]\na = \"7hexeYES\"\nb = \"7hexeYES\"".to_owned(),
        ),
        (
            "an empty shape",
            "[[check.pair]]\na = \"\"\nb = \"7hexeNO\"".to_owned(),
        ),
        ("a missing b", "[[check.pair]]\na = \"7hexeYES\"".to_owned()),
    ] {
        assert!(
            Check::from_toml(pair_check(&pairs).as_bytes(), &NoFileResolver).is_err(),
            "unexpected issue: {why} loaded"
        );
    }
}
