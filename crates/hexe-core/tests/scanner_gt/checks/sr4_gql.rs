//! `graphql-get-mutation` (M4/SR4, roadmap §5 M4, CWE-352): TP, safe
//! twins, FP traps and the roadmap cases — matched (the re-shaped GET
//! carrying the mutation is answered like the POST baseline and echoes
//! the canary operation name, with no errors array), not matched (the
//! endpoint refuses mutations over GET while answering queries over
//! GET), the uniform-page case (everything answered alike — the
//! canary-name member keeps it quiet; the record wanted inconclusive,
//! deviation pinned here), inconclusive (the probe answer cut at the
//! client's size limit) and the budget cap.
//!
//! INTRUSIVE (`class = "intrusive"` in the TOML, per Elli's payload
//! decision 2026-12-22 grouping this check with negative-value-accepted —
//! overriding the record's `intrusiveness: standard`): off by default, in
//! NO default profile; the description and verify text warn that a
//! honoured mutation may already have changed data on the target.
//!
//! The mutation document is USER-SUPPLIED ONLY — required scan-time param
//! `mutation_document` (a built-in cannot use `payloads = "@file"`:
//! NoFileResolver), with a canary operation name; a second required param
//! `canary_operation` names what the answer must echo. Every fixture that
//! runs supplies both via `.param(...)`; without them the run is refused
//! before any send — pinned by the standalone tests
//! `gql_without_params_is_refused_before_any_send` and
//! `gql_short_values_are_refused_before_any_send` (mirroring sc6.rs),
//! which also assert zero requests reached the server.
//!
//! The re-shape is step rewrites on the one insertion step: method ->
//! GET, param.append -> `query={{params.mutation_document}}` (the
//! AppendPair encoding splits the value at its `=` into a new form-encoded
//! pair; distinct_names yields an append point even on a query-less URL),
//! body.json.raw -> "" (body emptied, Content-Length re-fixed). The mock
//! apps judge the DOCUMENT (mutation vs query), not a marker word: they
//! read it from the URL query (decoded) or the body, exactly where the
//! re-shaped probe puts it. `trap_validation_error` pins the load-bearing
//! negated errors member: a refusal whose error text echoes the canary
//! field name must stay quiet. The record's query-only control leg is not
//! sent (its answer cannot be judged in-engine — no per-member `on`); the
//! comparator note in REPORT.md describes the manual confirmation.
//! Nothing leaves loopback.

use hexe_core::findings::Severity;
use hexe_core::scanner::ScanError;

use crate::assert::{describe, fixture, run_or_panic};
use crate::fixture::{
    app, grade, post_form, post_json, AppFactory, Band, Case, Evidence, Expect, Fixture, RunOpts,
};
use crate::req::Req;
use crate::server::{Body, Ctx, Reply};

/// The graphql-get-mutation check (M4 family; the SR3 siblings live in `sr3*.rs`).
const GQL: &str = "graphql-get-mutation";

/// The scan-time parameter carrying the observed mutation document.
const DOC_PARAM: &str = "mutation_document";

/// The scan-time parameter naming the canary operation the answer must echo.
const CANARY_PARAM: &str = "canary_operation";

/// The mutation document the fixtures supply (canary operation name inside).
const DOC: &str = "mutation { hexeCanaryMutation }";

/// The canary operation name the fixtures supply.
const CANARY: &str = "hexeCanaryMutation";

/// The GraphQL endpoint path.
const GQL_PATH: &str = "/api/1/graphql";

/// The POST request under test: the observed mutation document in a JSON body.
const DOC_BODY: &str = r#"{"query":"mutation { hexeCanaryMutation }","variables":{}}"#;

/// A static page no document ever changes (the uniform / budget apps).
const STATIC_PAGE: &str = "<html><body><h1>Shop</h1><p>Fresh offers every day.</p></body></html>";

/// The client's body cap in the truncation fixture.
const TRUNC_CAP: usize = 4096;

/// A 200 whose body streams far past [`TRUNC_CAP`] (the client cuts it).
fn huge() -> Reply {
    let mut r = Reply::ok("");
    r.body = Body::Huge(256 * 1024);
    r
}

/// The success answer for an executed mutation (echoes the canary name).
fn mutation_ok() -> Reply {
    Reply::ok(format!(r#"{{"data":{{"{CANARY}":"ok"}}}}"#))
}

/// The success answer for a query-only document.
fn query_ok() -> Reply {
    Reply::ok(r#"{"data":{"hexeCanaryQuery":"ok"}}"#)
}

/// The document of a request: the URL `query` param (decoded) or the body.
fn document_of(req: &Req) -> String {
    req.query("query")
        .or_else(|| req.json("query"))
        .unwrap_or_default()
}

/// Whether the request carries a mutation document (the URL param or the
/// body — the re-shaped probe carries it in the URL, the baseline POST in
/// the body). Case-sensitive: the canary name `hexeCanaryMutation` must
/// not itself read as the keyword.
fn is_mutation(req: &Req) -> bool {
    let doc = document_of(req);
    doc.contains("mutation") || String::from_utf8_lossy(&req.body).contains("mutation")
}

/// Percent-encode a document for a fixture URL (non-alphanumerics as %XX).
fn enc(doc: &str) -> String {
    doc.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The vulnerable mock: honours mutation documents on ANY method (POST
/// baseline and re-shaped GET alike) — the vulnerability under test.
fn honouring() -> AppFactory {
    app(|req: &Req, _ctx: &Ctx| {
        if is_mutation(req) {
            mutation_ok()
        } else {
            query_ok()
        }
    })
}

/// Every `graphql-get-mutation` fixture.
pub fn all() -> Vec<Fixture> {
    let post = || post_json(GQL_PATH, DOC_BODY, &[]);
    vec![
        // TP: the re-shaped GET carrying the mutation is answered like the
        // POST baseline (identical success answer echoing the canary name,
        // no errors array) — mode "all" needs all three members.
        Fixture::new(
            GQL,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            post(),
            "query",
            honouring(),
        )
        .param(DOC_PARAM, DOC)
        .param(CANARY_PARAM, CANARY)
        .evidence(Evidence::Span(CANARY)),
        // Safe twin: the endpoint refuses mutations over GET (405 with an
        // errors answer) while answering queries over GET and mutations
        // over POST — the compliant behaviour, correctly quiet.
        Fixture::new(
            GQL,
            "twin_refuses_get",
            Case::Twin,
            Expect::Quiet,
            post(),
            "query",
            app(|req: &Req, _ctx: &Ctx| {
                if req.method == "GET" && is_mutation(req) {
                    Reply::new(
                        405,
                        r#"{"errors":[{"message":"Mutations over GET are not allowed"}]}"#,
                    )
                } else if is_mutation(req) {
                    mutation_ok()
                } else {
                    query_ok()
                }
            }),
        )
        .param(DOC_PARAM, DOC)
        .param(CANARY_PARAM, CANARY),
        // Safe twin: every request answered with the same static page (the
        // record's "answers everything alike" — wanted INCONCLUSIVE; the
        // canary-name member misses on a uniform page, so the engine reads
        // not-matched. Deviation pinned here and in the record's Built
        // note; no engine change made).
        Fixture::new(
            GQL,
            "twin_uniform",
            Case::Twin,
            Expect::Quiet,
            post(),
            "query",
            app(|_req: &Req, _ctx: &Ctx| Reply::ok(STATIC_PAGE)),
        )
        .param(DOC_PARAM, DOC)
        .param(CANARY_PARAM, CANARY),
        // Trap: a validation error that ECHOES the canary field name (any
        // method) — the negated errors member is load-bearing: without it
        // the echoed name plus the alike baseline would fire.
        Fixture::new(
            GQL,
            "trap_validation_error",
            Case::Trap("validation-error"),
            Expect::Quiet,
            post(),
            "query",
            app(|req: &Req, _ctx: &Ctx| {
                if is_mutation(req) {
                    Reply::ok(format!(
                        r#"{{"errors":[{{"message":"Cannot query field '{CANARY}'"}}]}}"#
                    ))
                } else {
                    query_ok()
                }
            }),
        )
        .param(DOC_PARAM, DOC)
        .param(CANARY_PARAM, CANARY),
        // Trap: a WAF blocking the re-shaped GET (403 block page) — no
        // canary name, diverging status, quiet.
        Fixture::new(
            GQL,
            "trap_waf",
            Case::Trap("waf-block"),
            Expect::Quiet,
            post(),
            "query",
            app(|req: &Req, _ctx: &Ctx| {
                if req.method == "GET" {
                    Reply::new(403, "<html><body><h1>Blocked</h1></body></html>")
                } else if is_mutation(req) {
                    mutation_ok()
                } else {
                    query_ok()
                }
            }),
        )
        .param(DOC_PARAM, DOC)
        .param(CANARY_PARAM, CANARY),
        // The probe answer cut at the client's size limit is not judged.
        Fixture::new(
            GQL,
            "inconclusive_truncated",
            Case::Twin,
            Expect::InconclusiveBecause("size limit"),
            post(),
            "query",
            app(|req: &Req, _ctx: &Ctx| {
                if req.method == "GET" && is_mutation(req) {
                    huge()
                } else if is_mutation(req) {
                    mutation_ok()
                } else {
                    query_ok()
                }
            }),
        )
        .param(DOC_PARAM, DOC)
        .param(CANARY_PARAM, CANARY)
        .client_cap(TRUNC_CAP),
        // Budget cap: a static page never matches, so the probe is
        // attempted; the patched cap (baseline + 2 controls = 3) leaves it
        // unsent — the run ends inconclusive, never "clean".
        Fixture::new(
            GQL,
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            post(),
            "query",
            app(|_req: &Req, _ctx: &Ctx| Reply::ok(STATIC_PAGE)),
        )
        .param(DOC_PARAM, DOC)
        .param(CANARY_PARAM, CANARY)
        .patch("max_requests = 8", "max_requests = 3"),
        // Variant: the document rides in a form body (body.form.query
        // context). body.json.raw resolves to no point on a form request
        // and is skipped — the GET keeps the form body, which the mock
        // ignores; the query param still carries the document.
        Fixture::new(
            GQL,
            "var_form",
            Case::Variant("form"),
            Expect::Fire(None),
            post_form(GQL_PATH, "query=mutation+%7B+hexeCanaryMutation+%7D", &[]),
            "query",
            honouring(),
        )
        .param(DOC_PARAM, DOC)
        .param(CANARY_PARAM, CANARY),
        // Variant: the document already rides in the URL (param.query
        // context) on a POST — the re-shape only flips the method and
        // appends a second copy of the pair.
        Fixture::new(
            GQL,
            "var_param",
            Case::Variant("param"),
            Expect::Fire(None),
            post_json(&format!("{GQL_PATH}?query={}", enc(DOC)), "{}", &[]),
            "query",
            honouring(),
        )
        .param(DOC_PARAM, DOC)
        .param(CANARY_PARAM, CANARY),
        Fixture::na(
            GQL,
            "var_header",
            Case::Variant("header"),
            "header.value is not in the check's contexts",
        ),
        Fixture::na(
            GQL,
            "var_cookie",
            Case::Variant("cookie"),
            "cookie.value is not in the check's contexts",
        ),
    ]
}

crate::fixture_tests!(
    "graphql-get-mutation";
    tp, twin_refuses_get, twin_uniform, trap_validation_error, trap_waf,
    inconclusive_truncated, budget_cut, var_form, var_param
);
crate::standard_tests!("graphql-get-mutation");

/// Both params are required: without them the run is refused before any
/// send (an intrusive check never spends traffic on a run that cannot
/// judge). Mirrors `nv_without_markers_is_refused_before_any_send` in
/// sr4_negative.rs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gql_without_params_is_refused_before_any_send() {
    let f = fixture(GQL, "tp");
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
            assert!(missing.iter().any(|m| m == DOC_PARAM), "{missing:?}");
            assert!(missing.iter().any(|m| m == CANARY_PARAM), "{missing:?}");
        }
        Err(e) => panic!("{}: unexpected error {e}", f.id),
        Ok(r) => panic!("{}: ran without params: {}", f.id, describe(&r.verdict)),
    }
    assert_eq!(run.server.in_count(), 0, "{}: sent without params", f.id);
}

/// Values under the declared minimums (document < 8, canary name < 4) are
/// refused before any send, naming the parameter. Mirrors
/// `nv_short_marker_is_refused_before_any_send` in sr4_negative.rs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gql_short_values_are_refused_before_any_send() {
    let f = fixture(GQL, "tp");
    for (doc, canary, refused) in [
        ("mutate", CANARY, DOC_PARAM),
        ("query{}", CANARY, DOC_PARAM),
        (DOC, "ok", CANARY_PARAM),
        (DOC, "1", CANARY_PARAM),
    ] {
        let run = run_or_panic(
            &f,
            RunOpts {
                check_params: Some(vec![
                    (DOC_PARAM, doc.to_owned()),
                    (CANARY_PARAM, canary.to_owned()),
                ]),
                ..RunOpts::default()
            },
        )
        .await;
        match &run.report {
            Err(ScanError::ParamRefused { name, .. }) => assert_eq!(name, refused),
            Err(e) => panic!(
                "{}: doc {doc:?} canary {canary:?}: unexpected error {e}",
                f.id
            ),
            Ok(r) => panic!(
                "{}: doc {doc:?} canary {canary:?} too short, yet ran: {}",
                f.id,
                describe(&r.verdict)
            ),
        }
        assert_eq!(
            run.server.in_count(),
            0,
            "{}: sent with short values doc {doc:?} canary {canary:?}",
            f.id
        );
    }
}
