//! The access-control family (plan §4): `session-not-enforced`,
//! `auth-header-not-enforced`, `csrf-token-not-validated`,
//! `origin-not-validated`, `identifier-enumeration`. Q5: the public-page
//! trap expects a tentative issue with verify text until SC5 adds the
//! "authenticated" precondition.

use std::sync::Arc;

use hexe_core::findings::Severity;

use crate::apps::{dynamic_page, jitter_real, random_500};
use crate::fixture::{
    app, get, post_form, post_json, AppFactory, Band, Case, Evidence, Expect, Fixture, Grade,
};
use crate::req::{Req, Src};
use crate::server::Reply;

/// Info, tentative, with verify text (the family's grade).
const LEAD: Grade = lead(Severity::Info);

/// The family's grade at `severity` (D4: CSRF ships as low).
const fn lead(severity: Severity) -> Grade {
    Grade {
        severity,
        band: Band::Tentative,
        verify: true,
    }
}

const SIGNED_IN: &str =
    "<h1>Account</h1><p>Signed in as alice · <a href=\"/logout\">Log out</a></p><p>balance: 42</p>";
const PUBLIC: &str = "<h1>Opening hours</h1><p>Mon–Fri 9–17</p>";
const DONE: &str = "<p>Transfer complete. <a href=\"/logout\">Log out</a></p>";

/// Answers `page` whatever the credential.
fn ignores(page: &'static str) -> AppFactory {
    app(move |_req, _ctx| Reply::ok(page))
}

/// A dynamic page whatever the credential.
fn ignores_dynamic(extra: &'static str) -> AppFactory {
    app(move |_req, ctx| Reply::ok(dynamic_page(ctx, extra)))
}

/// `page` when `ok(req)`, else `deny`.
fn enforces(
    page: &'static str,
    ok: impl Fn(&Req) -> bool + Send + Sync + 'static,
    deny: fn() -> Reply,
) -> AppFactory {
    let ok = Arc::new(ok);
    app(move |req, _ctx| if ok(req) { Reply::ok(page) } else { deny() })
}

fn to_login() -> Reply {
    Reply::new(302, "").header("Location", "/login")
}
fn unauthorized() -> Reply {
    Reply::new(401, "<p>sign in required</p>")
}
fn forbidden() -> Reply {
    Reply::new(403, "<p>request rejected</p>")
}

/// The standard family fixtures for one check.
#[allow(clippy::too_many_arguments)]
fn family(
    check: &'static str,
    grade: Grade,
    request: &dyn Fn() -> String,
    point: &'static str,
    page: &'static str,
    ok: fn(&Req) -> bool,
    deny: fn() -> Reply,
) -> Vec<Fixture> {
    vec![
        Fixture::new(
            check,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade)),
            request(),
            point,
            ignores(page),
        )
        .evidence(Evidence::ProbeTxn),
        Fixture::new(
            check,
            "twin",
            Case::Twin,
            Expect::Quiet,
            request(),
            point,
            enforces(page, ok, deny),
        ),
        // Q5: reported, tentative, with the verify text.
        Fixture::new(
            check,
            "trap_public_page",
            Case::Trap("public-page"),
            Expect::Fire(Some(grade)),
            request(),
            point,
            ignores(PUBLIC),
        ),
        // A per-response token must not read as "changed".
        Fixture::new(
            check,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Fire(None),
            request(),
            point,
            ignores_dynamic("<p>Signed in as alice · <a href=\"/logout\">Log out</a></p>"),
        ),
        Fixture::new(
            check,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            request(),
            point,
            random_500(enforces(page, ok, deny)),
        ),
    ]
}

// --- session-not-enforced ---------------------------------------------------

/// The `session-not-enforced` fixtures.
pub fn session_not_enforced() -> Vec<Fixture> {
    let c = "session-not-enforced";
    let req = || get("/app/1/account", &["Cookie: session=abc123; theme=dark"]);
    let mut v = family(
        c,
        LEAD,
        &req,
        "session",
        SIGNED_IN,
        |r| r.cookie("session").as_deref() == Some("abc123"),
        to_login,
    );
    v.push(Fixture::new(
        c,
        "var_second_cookie",
        Case::Variant("second-cookie"),
        Expect::Fire(None),
        get("/app/1/account", &["Cookie: theme=dark; sid=abc123"]),
        "sid",
        ignores(SIGNED_IN),
    ));
    v
}

// --- auth-header-not-enforced -----------------------------------------------

/// The `auth-header-not-enforced` fixtures.
pub fn auth_header_not_enforced() -> Vec<Fixture> {
    let c = "auth-header-not-enforced";
    let req = || get("/app/1/account", &["Authorization: Bearer real-token"]);
    let mut v = family(
        c,
        LEAD,
        &req,
        "Authorization",
        SIGNED_IN,
        |r| r.header("authorization").as_deref() == Some("Bearer real-token"),
        unauthorized,
    );
    v.push(Fixture::new(
        c,
        "var_basic_scheme",
        Case::Variant("basic-scheme"),
        Expect::Fire(None),
        get("/app/1/account", &["Authorization: Basic YWxpY2U6aGV4ZQ=="]),
        "Authorization",
        ignores(SIGNED_IN),
    ));
    v
}

// --- csrf-token-not-validated -----------------------------------------------

/// The `csrf-token-not-validated` fixtures.
pub fn csrf_token_not_validated() -> Vec<Fixture> {
    let c = "csrf-token-not-validated";
    let req = || post_form("/app/1/transfer", "amount=5&csrf_token=tok123&to=bob", &[]);
    let mut v = family(
        c,
        lead(Severity::Low),
        &req,
        "csrf_token",
        DONE,
        |r| r.form("csrf_token").as_deref() == Some("tok123"),
        forbidden,
    );
    v.push(Fixture::new(
        c,
        "var_token_header",
        Case::Variant("token-header"),
        Expect::Fire(None),
        post_form(
            "/app/1/transfer",
            "amount=5&to=bob",
            &["X-CSRF-Token: tok123"],
        ),
        "X-CSRF-Token",
        ignores(DONE),
    ));
    v.push(Fixture::new(
        c,
        "var_token_nested_json",
        Case::Variant("nested-json"),
        Expect::Fire(None),
        post_json(
            "/app/1/transfer",
            r#"{"data":{"csrf_token":"tok123","amount":5,"to":"bob"}}"#,
            &[],
        ),
        "csrf_token",
        ignores(DONE),
    ));
    // The precondition: a GET is not state-changing.
    v.push(Fixture::new(
        c,
        "precondition_get_not_applicable",
        Case::Trap("get-method"),
        Expect::NotApplicable,
        get("/app/1/transfer?csrf_token=tok123", &[]),
        "csrf_token",
        ignores(DONE),
    ));
    v
}

// --- origin-not-validated ---------------------------------------------------

/// The `origin-not-validated` fixtures.
pub fn origin_not_validated() -> Vec<Fixture> {
    let c = "origin-not-validated";
    let req = || {
        post_form(
            "/app/1/transfer",
            "amount=5&to=bob",
            &["Origin: https://shop.test"],
        )
    };
    let mut v = family(
        c,
        LEAD,
        &req,
        "Origin",
        DONE,
        |r| r.header("origin").as_deref() == Some("https://shop.test"),
        forbidden,
    );
    v.push(Fixture::new(
        c,
        "var_referer",
        Case::Variant("referer"),
        Expect::Fire(None),
        post_form(
            "/app/1/transfer",
            "amount=5&to=bob",
            &["Referer: https://shop.test/app/1/form"],
        ),
        "Referer",
        ignores(DONE),
    ));
    v
}

// --- identifier-enumeration -------------------------------------------------

const IE: &str = "identifier-enumeration";
const UNIFORM: &str = "<p>Invalid username or password.</p>";

/// The `identifier-enumeration` fixtures (no time scale: the 150 ms
/// threshold is used as shipped).
pub fn identifier_enumeration() -> Vec<Fixture> {
    let req = || post_form("/app/1/login", "username=alice&password=wrong", &[]);
    let p = "username";
    let uniform = || app(|_req, _ctx| Reply::new(401, UNIFORM));
    vec![
        Fixture::new(
            IE,
            "tp",
            Case::Tp,
            Expect::Fire(Some(LEAD)),
            req(),
            p,
            app(|req, _ctx| {
                if Src::Form("username").get(req).as_deref() == Some("alice") {
                    Reply::new(401, "<p>Wrong password for this account.</p>")
                } else {
                    Reply::new(
                        404,
                        "<p>No such user. Would you like to register a new account?</p>",
                    )
                }
            }),
        )
        .evidence(Evidence::ProbeTxn),
        Fixture::new(IE, "twin", Case::Twin, Expect::Quiet, req(), p, uniform()),
        // Jitter of 0–300 ms against the 150 ms `time` member: the baseline
        // spread (up to 2x the threshold) is too wide to judge, so the run
        // may end inconclusive ("baseline too noisy", plan §14 R1) but must
        // never report an issue.
        Fixture::new(
            IE,
            "trap_jitter",
            Case::Trap("jitter"),
            Expect::NoIssue,
            req(),
            p,
            jitter_real(uniform(), 150.0, 150.0),
        ),
        // Plain jitter within half the threshold (150 ± 37.5 ms): judgeable,
        // and quiet — an ordinary "not matched".
        Fixture::new(
            IE,
            "trap_jitter_small",
            Case::Trap("jitter-small"),
            Expect::NotMatched,
            req(),
            p,
            jitter_real(uniform(), 150.0, 37.5),
        ),
        Fixture::new(
            IE,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            req(),
            p,
            app(|_req, ctx| Reply::new(401, dynamic_page(ctx, UNIFORM))),
        ),
        Fixture::new(
            IE,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            req(),
            p,
            random_500(uniform()),
        ),
        // The same answer, but an unknown user is answered 450 ms slower.
        Fixture::new(
            IE,
            "var_time_only",
            Case::Variant("time-only"),
            Expect::Fire(None),
            req(),
            p,
            app(|req, _ctx| {
                let r = Reply::new(401, UNIFORM);
                if Src::Form("username").get(req).as_deref() == Some("alice") {
                    r
                } else {
                    r.delayed(std::time::Duration::from_millis(450))
                }
            }),
        ),
        Fixture::na(
            IE,
            "trap_public_page",
            Case::Trap("public-page"),
            "the check tampers an identifier, not a credential",
        ),
    ]
}

/// Every access-control fixture.
pub fn all() -> Vec<Fixture> {
    let mut v = session_not_enforced();
    v.extend(auth_header_not_enforced());
    v.extend(csrf_token_not_validated());
    v.extend(origin_not_validated());
    v.extend(identifier_enumeration());
    v
}

mod session_not_enforced_tests {
    crate::fixture_tests!("session-not-enforced"; tp, twin, trap_public_page, trap_dynamic,
        trap_random_500, var_second_cookie, adv_trap_truncated_identical);
    crate::standard_tests!("session-not-enforced");
}

mod auth_header_not_enforced_tests {
    crate::fixture_tests!("auth-header-not-enforced"; tp, twin, trap_public_page, trap_dynamic,
        trap_random_500, var_basic_scheme);
    crate::standard_tests!("auth-header-not-enforced");
}

mod csrf_token_not_validated_tests {
    crate::fixture_tests!("csrf-token-not-validated"; tp, twin, trap_public_page, trap_dynamic,
        trap_random_500, var_token_header, var_token_nested_json,
        precondition_get_not_applicable);
    crate::standard_tests!("csrf-token-not-validated");
}

mod origin_not_validated_tests {
    crate::fixture_tests!("origin-not-validated"; tp, twin, trap_public_page, trap_dynamic,
        trap_random_500, var_referer);
    crate::standard_tests!("origin-not-validated");
}

mod identifier_enumeration_tests {
    crate::fixture_tests!("identifier-enumeration"; tp, twin, trap_jitter, trap_jitter_small, trap_dynamic,
        trap_random_500, var_time_only, adv_trap_successful_login_template);
    crate::standard_tests!("identifier-enumeration");
}
