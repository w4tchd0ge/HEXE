//! `reflected-input`, `reflection-context`, `header-reflection` (plan §4).

use hexe_core::findings::Severity;

use crate::apps::{dynamic_page, echo, fixed, map, waf_char};
use crate::fixture::{
    app, get, grade, post_json, with_body, Band, Case, Evidence, Expect, Fixture,
};
use crate::req::{html_encode, percent_decode, Src};
use crate::server::Reply;

const SEARCH: &str = "/app/1/search?q=hello";

fn p(v: &str) -> String {
    format!("<html><body><p>Results for {v}</p></body></html>")
}

// --- reflected-input --------------------------------------------------------

const RI: &str = "reflected-input";

/// The `reflected-input` fixtures.
pub fn reflected_input() -> Vec<Fixture> {
    let raw_echo = || echo(Src::Query("q"), p);
    vec![
        Fixture::new(
            RI,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Info, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            raw_echo(),
        )
        .evidence(Evidence::Span("hexeR3Fl3ct0rZ9")),
        // D1: the value is used (it changes the page) but never echoed.
        Fixture::new(
            RI,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            echo(Src::Query("q"), |v| p(&format!("{} results", v.len() % 7))),
        ),
        Fixture::na(
            RI,
            "trap_encoded_html",
            Case::Trap("encoded"),
            "D1: the check reports an echo; an alphanumeric marker is unchanged by encoding (reflection-context's job)",
        ),
        Fixture::na(
            RI,
            "trap_encoded_url",
            Case::Trap("encoded"),
            "D1: the check reports an echo; an alphanumeric marker is unchanged by encoding (reflection-context's job)",
        ),
        Fixture::na(
            RI,
            "trap_encoded_json",
            Case::Trap("encoded"),
            "D1: the check reports an echo; an alphanumeric marker is unchanged by encoding (reflection-context's job)",
        ),
        Fixture::new(
            RI,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, ctx| Reply::ok(dynamic_page(ctx, "<p>No results.</p>"))),
        ),
        Fixture::new(
            RI,
            "trap_quoted_error",
            Case::Trap("quoted-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            fixed(
                "<p>Help: if you see \"You have an error in your SQL syntax\" contact support.</p>",
            ),
        ),
        Fixture::new(
            RI,
            "trap_marker_in_baseline",
            Case::Trap("marker-in-baseline"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            fixed("<p>Sample marker for testers: hexeR3Fl3ct0rZ9<>\"'</p>"),
        ),
        Fixture::na(
            RI,
            "var_nested_json",
            Case::Variant("nested-json"),
            "body.json.value is not in the check's contexts",
        ),
        Fixture::new(
            RI,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get(SEARCH, &["X-Hexe-Note: hello"]),
            "X-Hexe-Note",
            echo(Src::Header("X-Hexe-Note"), p),
        ),
        Fixture::new(
            RI,
            "var_encoded",
            Case::Variant("encoded"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            echo(Src::Query("q"), |v| p(&percent_decode(v))),
        ),
        Fixture::new(
            RI,
            "var_content_type",
            Case::Variant("content-type"),
            Expect::Fire(None),
            with_body(
                "POST",
                "/app/1/search",
                "application/x-www-form-urlencoded; charset=UTF-8",
                "q=hello",
                &[],
            ),
            "q",
            echo(Src::Form("q"), p),
        ),
        Fixture::na(
            RI,
            "var_second_order",
            Case::Variant("second-order"),
            "the check does not claim second-order reflection",
        ),
        Fixture::na(
            RI,
            "var_cookie",
            Case::Variant("cookie"),
            "cookie.value is not in the check's contexts",
        ),
    ]
}

// --- reflection-context -----------------------------------------------------

const RC: &str = "reflection-context";

/// Encodes each syntax class differently (all of them correctly).
fn mixed_encode(v: &str) -> String {
    v.chars()
        .map(|c| match c {
            '<' => "&lt;".to_owned(),
            '>' => "&gt;".to_owned(),
            '"' => "&#34;".to_owned(),
            '\'' => "%27".to_owned(),
            '`' => "&#96;".to_owned(),
            '\\' => "&#92;".to_owned(),
            '{' => "&#123;".to_owned(),
            '}' => "&#125;".to_owned(),
            c => c.to_string(),
        })
        .collect()
}

/// The `reflection-context` fixtures.
pub fn reflection_context() -> Vec<Fixture> {
    let raw_echo = || echo(Src::Query("q"), p);
    vec![
        // `<` and `"` survive in an HTML body: raised to medium.
        Fixture::new(
            RC,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Medium, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            raw_echo(),
        )
        .evidence(Evidence::Span("hexeRfx7Ctx<>"))
        .issues(6),
        Fixture::new(
            RC,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            echo(Src::Query("q"), |v| p(&html_encode(v))),
        ),
        Fixture::new(
            RC,
            "trap_encoded",
            Case::Trap("encoded"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            echo(Src::Query("q"), |v| p(&mixed_encode(v))),
        ),
        // A WAF that blocks `<` only: the other five classes are reported.
        Fixture::new(
            RC,
            "trap_waf_lt_only",
            Case::Trap("waf-block"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            waf_char(raw_echo(), Src::Query("q"), '<'),
        )
        .issues(5)
        .payload_excludes("<"),
        Fixture::new(
            RC,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json("/app/1/search", r#"{"filter":{"meta":{"q":"hello"}}}"#, &[]),
            "q",
            echo(Src::Json("q"), p),
        ),
        Fixture::new(
            RC,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            get(SEARCH, &["Cookie: pref=hello"]),
            "pref",
            echo(Src::Cookie("pref"), p),
        ),
        Fixture::new(
            RC,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get(SEARCH, &["X-Hexe-Note: hello"]),
            "X-Hexe-Note",
            echo(Src::Header("X-Hexe-Note"), p),
        ),
        Fixture::new(
            RC,
            "var_content_type",
            Case::Variant("content-type"),
            Expect::Fire(None),
            with_body(
                "POST",
                "/app/1/search",
                "application/vnd.api+json",
                r#"{"q":"hello"}"#,
                &[],
            ),
            "q",
            echo(Src::Json("q"), p),
        ),
    ]
}

// --- header-reflection ------------------------------------------------------

const HR: &str = "header-reflection";

/// The `header-reflection` fixtures.
pub fn header_reflection() -> Vec<Fixture> {
    let in_header = |src: Src| {
        app(move |req, _ctx| {
            Reply::ok("<p>ok</p>").header("X-Echo", src.get(req).unwrap_or_default())
        })
    };
    vec![
        Fixture::new(
            HR,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Low, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            in_header(Src::Query("q")),
        )
        .evidence(Evidence::Span("hexeHdrR3flect0r5")),
        Fixture::new(
            HR,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            echo(Src::Query("q"), p),
        ),
        Fixture::na(
            HR,
            "trap_encoded_location",
            Case::Trap("encoded"),
            "D1: the check reports an echo; an alphanumeric marker is unchanged by percent-encoding",
        ),
        Fixture::new(
            HR,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, ctx| Reply::ok(dynamic_page(ctx, "")).header("X-Request-Id", ctx.token())),
        ),
        Fixture::new(
            HR,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            get(SEARCH, &["Cookie: pref=hello"]),
            "pref",
            app(|req, _ctx| {
                let v = req.cookie("pref").unwrap_or_default();
                Reply::ok("<p>ok</p>").header("Set-Cookie", format!("pref={v}; Path=/"))
            }),
        ),
        Fixture::new(
            HR,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json("/app/1/prefs", r#"{"user":{"prefs":{"q":"hello"}}}"#, &[]),
            "q",
            in_header(Src::Json("q")),
        ),
        Fixture::new(
            HR,
            "var_encoded",
            Case::Variant("encoded"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            map(in_header(Src::Query("q")), |inner| {
                std::sync::Arc::new(move |req, ctx| {
                    let mut r = inner(req, ctx);
                    for (_, v) in &mut r.headers {
                        *v = percent_decode(v);
                    }
                    r
                })
            }),
        ),
    ]
}

mod reflected_input_tests {
    crate::fixture_tests!("reflected-input"; tp, twin, trap_dynamic, trap_quoted_error, trap_marker_in_baseline,
        var_header, var_encoded, var_content_type,
        adv_trap_marker_sometimes, adv_var_chunked_split, adv_var_gzip,
        adv_var_waf_specials, adv_trap_gzip_past_cap, adv_var_bogus_gzip_header);
    crate::standard_tests!("reflected-input");
}

mod reflection_context_tests {
    crate::fixture_tests!("reflection-context"; tp, twin, trap_encoded, trap_waf_lt_only,
        var_nested_json, var_cookie, var_header, var_content_type, adv_var_chunked_split,
        adv_var_gzip, adv_trap_json_response, adv_var_quote_stripped_in_bold);
    crate::standard_tests!("reflection-context");
}

mod header_reflection_tests {
    crate::fixture_tests!("header-reflection"; tp, twin, trap_dynamic,
        var_cookie, var_nested_json, var_encoded);
    crate::standard_tests!("header-reflection");
}
