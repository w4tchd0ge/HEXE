//! SC3 adversarial cases (Phase 4 QA, written before reading the SC3
//! code): precondition edges, an Oracle that recovers inside the wait,
//! duplicate hits, a channel the check does not claim, reflections outside
//! the body, and errors on every response. Each is listed in its check's
//! `fixture_tests!` in `sc3.rs`.

use hexe_core::oast::InteractionKind;

use super::sc3::{echo_from, fetch_from, labelled, oob, text_escape, BOTH, HTTP};
use crate::apps::GENERIC_500;
use crate::fixture::{app, get, post_form, Case, Expect, Fixture};
use crate::req::Src;
use crate::server::{OastMode, Reply};

const PREVIEW: &str = "<p>preview generated</p>";
const SENT: &str = "<p>invitation sent</p>";
const RESULTS: &str = crate::apps::RESULTS;
const SQL_ERR: &str = "You have an error in your SQL syntax; check the manual that corresponds \
     to your MySQL server version for the right syntax to use near '' at line 1";
/// Every hit twice.
const TWICE: &[InteractionKind] = &[
    InteractionKind::Dns,
    InteractionKind::Dns,
    InteractionKind::Http,
    InteractionKind::Http,
];

/// `external-interaction` adversarial cases.
pub fn external_interaction() -> Vec<Fixture> {
    const EXT: &str = "external-interaction";
    let url = || Src::Query("url");
    vec![
        // A version string is dotted but names no host.
        oob(
            EXT,
            "adv_trap_version_number",
            Case::Trap("version-number"),
            Expect::NotApplicable,
            get("/app/1/fetch?url=1.2.3", &[]),
            "url",
            fetch_from(url(), PREVIEW),
            OastMode::Prompt(BOTH),
        ),
        // Protocol-relative URL.
        oob(
            EXT,
            "adv_var_protocol_relative",
            Case::Variant("protocol-relative"),
            Expect::Fire(None),
            get("/app/1/fetch?url=//cdn.shop.test/a.png", &[]),
            "url",
            fetch_from(url(), PREVIEW),
            OastMode::Prompt(BOTH),
        ),
        // An IPv4 literal is a host.
        oob(
            EXT,
            "adv_var_ip_literal",
            Case::Variant("ip-literal"),
            Expect::Fire(None),
            get("/app/1/fetch?target=10.0.0.5", &[]),
            "target",
            fetch_from(Src::Query("target"), PREVIEW),
            OastMode::Prompt(BOTH),
        ),
        // The Oracle is down for 300 ms after the probe, then recovers
        // inside the 1 s wait: the hits must still count.
        oob(
            EXT,
            "adv_var_outage_recovers",
            Case::Variant("outage-recovers"),
            Expect::Fire(None),
            get("/app/1/fetch?url=https://cdn.shop.test/a.png", &[]),
            "url",
            fetch_from(url(), PREVIEW),
            OastMode::OutageBrief(300),
        ),
        // Every interaction twice: still one issue.
        oob(
            EXT,
            "adv_var_duplicate_hits",
            Case::Variant("duplicate-hits"),
            Expect::Fire(None),
            get("/app/1/fetch?url=https://cdn.shop.test/a.png", &[]),
            "url",
            fetch_from(url(), PREVIEW),
            OastMode::Prompt(TWICE),
        )
        .issues(1),
        // An smtp hit is not a fetch.
        oob(
            EXT,
            "adv_trap_smtp_only",
            Case::Trap("smtp-only"),
            Expect::Inconclusive,
            get("/app/1/fetch?url=https://cdn.shop.test/a.png", &[]),
            "url",
            fetch_from(url(), PREVIEW),
            OastMode::Prompt(&[InteractionKind::Smtp]),
        ),
    ]
}

/// `blind-injection-oast` adversarial cases.
pub fn blind_injection_oast() -> Vec<Fixture> {
    const BLIND: &str = "blind-injection-oast";
    vec![
        // The same generic 500 for every input, baseline included.
        oob(
            BLIND,
            "adv_trap_generic_500",
            Case::Trap("generic-error"),
            Expect::Inconclusive,
            get("/app/1/search?q=hello", &[]),
            "q",
            app(|_req, _ctx| Reply::new(500, GENERIC_500)),
            OastMode::Never,
        ),
        // The SQL error on every response (baseline too) as a 500: not new.
        oob(
            BLIND,
            "adv_trap_error_everywhere",
            Case::Trap("error-everywhere"),
            Expect::Inconclusive,
            get("/app/1/search?q=hello", &[]),
            "q",
            app(|_req, _ctx| {
                Reply::new(
                    500,
                    format!("<html><body><pre>{SQL_ERR}</pre></body></html>"),
                )
            }),
            OastMode::Never,
        ),
        // The error *and* the callback: one issue, graded by the callback.
        oob(
            BLIND,
            "adv_var_error_and_callback",
            Case::Variant("error-and-callback"),
            Expect::Fire(Some(crate::fixture::grade(
                hexe_core::findings::Severity::High,
                crate::fixture::Band::Certain,
            ))),
            get("/app/1/search?q=hello", &[]),
            "q",
            app(|req, ctx| {
                if labelled(&Src::Query("q"), req) {
                    ctx.oast_react(req);
                    Reply::new(
                        500,
                        format!("<html><body><pre>{SQL_ERR}</pre></body></html>"),
                    )
                } else {
                    Reply::ok(RESULTS)
                }
            }),
            OastMode::Prompt(BOTH),
        )
        .issues(1),
    ]
}

/// `rendered-fetch` adversarial cases.
pub fn rendered_fetch() -> Vec<Fixture> {
    const RENDER: &str = "rendered-fetch";
    vec![oob(
        RENDER,
        "adv_trap_smtp_only",
        Case::Trap("smtp-only"),
        Expect::Inconclusive,
        post_form("/app/1/profile", "website=https://shop.test/me", &[]),
        "website",
        fetch_from(Src::Form("website"), "<p>profile saved</p>"),
        OastMode::Prompt(&[InteractionKind::Smtp]),
    )]
}

/// `mail-interaction` adversarial cases.
pub fn mail_interaction() -> Vec<Fixture> {
    const MAIL: &str = "mail-interaction";
    let email = || Src::Form("email");
    vec![
        oob(
            MAIL,
            "adv_trap_domain_only",
            Case::Trap("domain-only"),
            Expect::NotApplicable,
            post_form("/app/1/invite", "email=@shop.test", &[]),
            "email",
            fetch_from(email(), SENT),
            OastMode::Prompt(&[InteractionKind::Smtp]),
        ),
        oob(
            MAIL,
            "adv_trap_local_part_only",
            Case::Trap("local-part-only"),
            Expect::NotApplicable,
            post_form("/app/1/invite", "email=alice@", &[]),
            "email",
            fetch_from(email(), SENT),
            OastMode::Prompt(&[InteractionKind::Smtp]),
        ),
        oob(
            MAIL,
            "adv_var_plus_tag",
            Case::Variant("plus-tag"),
            Expect::Fire(None),
            post_form("/app/1/invite", "email=alice+news@shop.test", &[]),
            "email",
            fetch_from(email(), SENT),
            OastMode::Prompt(&[InteractionKind::Smtp]),
        ),
        // An http fetch of the label is not mail.
        oob(
            MAIL,
            "adv_trap_http_only",
            Case::Trap("http-only"),
            Expect::Inconclusive,
            post_form("/app/1/invite", "email=alice@shop.test", &[]),
            "email",
            fetch_from(email(), SENT),
            OastMode::Prompt(HTTP),
        ),
    ]
}

/// `canary-oracle` adversarial cases.
pub fn canary_oracle() -> Vec<Fixture> {
    const CANARY: &str = "canary-oracle";
    vec![
        // The token comes back in a response header, not the body.
        oob(
            CANARY,
            "adv_var_reflect_in_header",
            Case::Variant("reflect-in-header"),
            Expect::Fire(None),
            get("/app/1/note?text=hello", &[]),
            "text",
            app(|req, _ctx| {
                let v = Src::Query("text").get(req).unwrap_or_default();
                Reply::ok("<p>note saved</p>").header("X-Note", text_escape(&v))
            }),
            OastMode::Never,
        ),
        // A reflecting app with the Oracle off: nothing is sent.
        oob(
            CANARY,
            "adv_trap_reflect_oracle_off",
            Case::Trap("oracle-off"),
            Expect::Inconclusive,
            get("/app/1/note?text=hello", &[]),
            "text",
            echo_from(Src::Query("text"), false),
            OastMode::Off,
        ),
        // The page always shows a fixed, unrelated label on the mock's
        // domain: not this probe's token.
        oob(
            CANARY,
            "adv_trap_foreign_label_in_page",
            Case::Trap("foreign-label"),
            Expect::Inconclusive,
            get("/app/1/note?text=hello", &[]),
            "text",
            app(|_req, _ctx| {
                Reply::ok("<p>see cgqp2ki4fdrtm5uq1r50yhkpwqsnhxnq7.oast.test for the demo</p>")
            }),
            OastMode::Never,
        ),
    ]
}

/// Every SC3 adversarial fixture.
pub fn all() -> Vec<Fixture> {
    let mut v = external_interaction();
    v.extend(blind_injection_oast());
    v.extend(rendered_fetch());
    v.extend(mail_interaction());
    v.extend(canary_oracle());
    v
}
