//! `error-dialect-{sql,xml,template,stacktrace}` (plan §4): one fixture set
//! per family, the "another family's error" trap and the cross-check that
//! exactly one family fires per fixture.

use hexe_core::findings::Severity;

use crate::apps::{random_500, waf, GENERIC_500, RESULTS};
use crate::fixture::{
    app, get, grade, post_json, with_body, AppFactory, Band, Case, Evidence, Expect, Fixture,
};
use crate::req::{percent_decode, Src};
use crate::server::Reply;

/// One error family.
pub struct Family {
    /// The check id.
    pub check: &'static str,
    /// Characters of the check's payloads that break the fixture's parser.
    pub triggers: &'static str,
    /// The family's error text.
    pub error: &'static str,
    /// Bytes the evidence span must cover.
    pub needle: &'static str,
    /// A generic-only error text (lowered to tentative), if the family has
    /// a generic pattern.
    pub generic: Option<&'static str>,
    /// The error text of another family (the cross-family trap).
    pub other: &'static str,
}

const SQL_ERR: &str = "You have an error in your SQL syntax; check the manual that corresponds \
     to your MySQL server version for the right syntax to use near 'hexeD1al' at line 1";
const XML_ERR: &str = "org.xml.sax.SAXParseException; lineNumber: 1; columnNumber: 9; The content \
     of elements must consist of well-formed character data or markup.";
const TPL_ERR: &str = "jinja2.exceptions.TemplateSyntaxError: unexpected end of template, \
     expected 'end of print statement'.";
const ST_ERR: &str = "Traceback (most recent call last):\n  File \"/srv/app/views.py\", line 12, \
     in search\n    rows = parse(q)\nValueError: unbalanced input";

/// The four families.
pub const FAMILIES: [Family; 4] = [
    Family {
        check: "error-dialect-sql",
        triggers: "'\"\\)",
        error: SQL_ERR,
        needle: "error in your SQL syntax",
        generic: Some("ERROR:  syntax error at or near \"hexeD1al\""),
        other: TPL_ERR,
    },
    Family {
        check: "error-dialect-xml",
        triggers: "<&]",
        error: XML_ERR,
        needle: "SAXParseException",
        generic: Some("XML parse error at line 1"),
        other: ST_ERR,
    },
    Family {
        check: "error-dialect-template",
        triggers: "{$<#",
        error: TPL_ERR,
        needle: "TemplateSyntaxError",
        generic: Some("template syntax error near line 1"),
        other: SQL_ERR,
    },
    Family {
        check: "error-dialect-stacktrace",
        triggers: "'\"{[(%",
        error: ST_ERR,
        needle: "Traceback (most recent call last)",
        generic: None,
        other: XML_ERR,
    },
];

const SEARCH: &str = "/app/1/search?q=hello";
const ALL_SPECIALS: &str = "'\"\\)<&]{$#[(%`";

/// A 500 with `error` when the value from `src` contains any trigger, else
/// the results page.
pub fn erroring(src: Src, triggers: &'static str, error: &'static str) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        if v.chars().any(|c| triggers.contains(c)) {
            Reply::new(
                500,
                format!("<html><body><h1>Error</h1><pre>{error}</pre></body></html>"),
            )
        } else {
            Reply::ok(RESULTS)
        }
    })
}

/// The fixtures of one family.
pub fn fixtures(fam: &Family) -> Vec<Fixture> {
    let c = fam.check;
    let q = || Src::Query("q");
    let mut v = vec![
        Fixture::new(
            c,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Medium, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            erroring(q(), fam.triggers, fam.error),
        )
        .evidence(Evidence::Span(fam.needle)),
        // The same 500 page, without the error text.
        Fixture::new(
            c,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            erroring(q(), fam.triggers, "An error occurred."),
        ),
        Fixture::new(
            c,
            "trap_generic_error",
            Case::Trap("generic-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::new(500, GENERIC_500)),
        ),
        Fixture::new(
            c,
            "trap_quoted_error",
            Case::Trap("quoted-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            {
                let err = fam.error;
                app(move |_req, _ctx| {
                    Reply::ok(format!(
                        "<h2>Troubleshooting</h2><p>If you see this message, contact support:</p><pre>{err}</pre>"
                    ))
                })
            },
        ),
        Fixture::new(
            c,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            random_500(app(|_req, _ctx| Reply::ok(RESULTS))),
        ),
        Fixture::new(
            c,
            "trap_waf",
            Case::Trap("waf-block"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            waf(erroring(q(), fam.triggers, fam.error), q()),
        ),
        Fixture::new(
            c,
            "trap_other_family",
            Case::Trap("other-family"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            erroring(q(), ALL_SPECIALS, fam.other),
        ),
        Fixture::new(
            c,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json("/app/1/search", r#"{"filter":{"meta":{"q":"hello"}}}"#, &[]),
            "q",
            erroring(Src::Json("q"), fam.triggers, fam.error),
        ),
        Fixture::new(
            c,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            get(SEARCH, &["Cookie: pref=hello"]),
            "pref",
            erroring(Src::Cookie("pref"), fam.triggers, fam.error),
        ),
        Fixture::new(
            c,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get(SEARCH, &["X-Hexe-Note: hello"]),
            "X-Hexe-Note",
            erroring(Src::Header("X-Hexe-Note"), fam.triggers, fam.error),
        ),
        Fixture::new(
            c,
            "var_encoded",
            Case::Variant("encoded"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            {
                let (t, e) = (fam.triggers, fam.error);
                app(move |req, _ctx| {
                    let v = percent_decode(&req.query("q").unwrap_or_default());
                    if v.chars().any(|ch| t.contains(ch)) {
                        Reply::new(500, format!("<pre>{e}</pre>"))
                    } else {
                        Reply::ok(RESULTS)
                    }
                })
            },
        ),
        Fixture::new(
            c,
            "var_content_type",
            Case::Variant("content-type"),
            Expect::Fire(None),
            with_body(
                "POST",
                "/app/1/search",
                "text/plain",
                r#"{"q":"hello"}"#,
                &[],
            ),
            "q",
            erroring(Src::Json("q"), fam.triggers, fam.error),
        ),
    ];
    match fam.generic {
        Some(text) => v.push(Fixture::new(
            c,
            "var_generic_pattern_lowered",
            Case::Variant("generic-only"),
            Expect::Fire(Some(grade(Severity::Medium, Band::Tentative))),
            get(SEARCH, &[]),
            "q",
            erroring(q(), fam.triggers, text),
        )),
        None => v.push(Fixture::na(
            c,
            "var_generic_pattern_lowered",
            Case::Variant("generic-only"),
            "the stack-trace family has no generic-only pattern",
        )),
    }
    v.push(Fixture::na(
        c,
        "var_second_order",
        Case::Variant("second-order"),
        "the check does not claim second-order errors",
    ));
    v
}

/// Every family's fixtures.
pub fn all() -> Vec<Fixture> {
    FAMILIES.iter().flat_map(fixtures).collect()
}

macro_rules! family_tests {
    ($m:ident, $check:literal, $($extra:ident),*) => {
        mod $m {
            crate::fixture_tests!($check; tp, twin, trap_generic_error, trap_quoted_error,
                trap_random_500, trap_waf, trap_other_family, var_nested_json, var_cookie,
                var_header, var_encoded, var_content_type $(, $extra)*);
            crate::standard_tests!($check);
        }
    };
}

family_tests!(
    sql_tests,
    "error-dialect-sql",
    var_generic_pattern_lowered,
    adv_trap_error_sometimes,
    adv_trap_quoted_error_echo,
    adv_trap_quoted_error_validation
);
family_tests!(xml_tests, "error-dialect-xml", var_generic_pattern_lowered);
family_tests!(
    template_tests,
    "error-dialect-template",
    var_generic_pattern_lowered
);
family_tests!(stacktrace_tests, "error-dialect-stacktrace", adv_var_gzip);

/// Cross-check: against each family's TP fixture, exactly that family fires.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cross_check_exactly_one_family_fires() {
    use crate::fixture::{load_check, run, RunOpts};
    let mut wrong = Vec::new();
    for fam in &FAMILIES {
        let tp = crate::assert::fixture(fam.check, "tp");
        for other in &FAMILIES {
            let check = load_check(other.check, &[]).unwrap();
            let r = run(
                &tp,
                RunOpts {
                    check: Some(check),
                    ..RunOpts::default()
                },
            )
            .await
            .unwrap_or_else(|e| panic!("{}: {e}", tp.id));
            let fired = r.report.as_ref().is_ok_and(|r| r.verdict.matched());
            if fired != (fam.check == other.check) {
                wrong.push(format!(
                    "{} on the {} fixture: fired = {fired}",
                    other.check, fam.check
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "cross-check: {wrong:?}");
}
