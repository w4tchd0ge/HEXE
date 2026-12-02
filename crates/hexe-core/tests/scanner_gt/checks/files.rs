//! `path-traversal`, `json-type-confusion`, `cache-key-candidate`,
//! `boundary-input` (plan §4).

use hexe_core::findings::Severity;

use crate::apps::{random_500, waf, GENERIC_500, RESULTS};
use crate::fixture::{
    app, get, grade, post_json, with_body, AppFactory, Band, Case, Evidence, Expect, Fixture,
};
use crate::req::{percent_decode, Src};
use crate::server::Reply;

// --- path-traversal ---------------------------------------------------------

const PT: &str = "path-traversal";
const FILE: &str = "/app/1/file?name=report.pdf";
const PASSWD: &str =
    "root:x:0:0:root:/root:/bin/bash\ndaemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin\n";
const WIN_INI: &str = "; for 16-bit app support\r\n[fonts]\r\n[extensions]\r\n[mci extensions]\r\n";

/// Serves the marker "file" for the traversal shapes in `src`.
fn files(src: Src, windows: bool, decode: bool) -> AppFactory {
    app(move |req, _ctx| {
        let mut v = src.get(req).unwrap_or_default();
        if decode {
            v = percent_decode(&v);
        }
        if v.contains("hexeTRAVERSAL_SHAPE_UNIX") {
            Reply::ok(PASSWD).ctype("text/plain")
        } else if windows && v.contains("hexeTRAVERSAL_SHAPE_WINDOWS") {
            Reply::ok(WIN_INI).ctype("text/plain")
        } else {
            Reply::ok("<html><body>document not found</body></html>")
        }
    })
}

/// The `path-traversal` fixtures.
pub fn path_traversal() -> Vec<Fixture> {
    let q = || Src::Query("name");
    vec![
        Fixture::new(
            PT,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get(FILE, &[]),
            "name",
            files(q(), false, false),
        )
        .evidence(Evidence::Span("root:x:0:0:")),
        // Two distinct file markers for two shapes: raised to certain.
        Fixture::new(
            PT,
            "var_two_shapes_certain",
            Case::Variant("two-shapes"),
            Expect::Fire(Some(grade(Severity::High, Band::Certain))),
            get(FILE, &[]),
            "name",
            files(q(), true, false),
        ),
        Fixture::new(
            PT,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(FILE, &[]),
            "name",
            app(|req, _ctx| {
                if req.query("name").unwrap_or_default().contains("TRAVERSAL") {
                    Reply::new(400, "<p>invalid file name</p>")
                } else {
                    Reply::ok("<html><body>document not found</body></html>")
                }
            }),
        ),
        Fixture::new(
            PT,
            "trap_quoted_error",
            Case::Trap("quoted-error"),
            Expect::Quiet,
            get(FILE, &[]),
            "name",
            app(|_req, _ctx| {
                Reply::ok(format!(
                    "<h2>Docs: the passwd format</h2><pre>{PASSWD}</pre>"
                ))
            }),
        ),
        Fixture::new(
            PT,
            "trap_generic_error",
            Case::Trap("generic-error"),
            Expect::Quiet,
            get(FILE, &[]),
            "name",
            app(|_req, _ctx| Reply::new(500, GENERIC_500)),
        ),
        Fixture::new(
            PT,
            "trap_waf",
            Case::Trap("waf-block"),
            Expect::Quiet,
            get(FILE, &[]),
            "name",
            waf(files(q(), true, false), q()),
        ),
        Fixture::new(
            PT,
            "var_encoded",
            Case::Variant("encoded"),
            Expect::Fire(None),
            get(FILE, &[]),
            "name",
            files(q(), false, true),
        ),
        Fixture::new(
            PT,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get(FILE, &["X-Hexe-File: report.pdf"]),
            "X-Hexe-File",
            files(Src::Header("X-Hexe-File"), false, false),
        ),
        Fixture::na(
            PT,
            "var_nested_json",
            Case::Variant("nested-json"),
            "body.json.value is not in the check's contexts",
        ),
    ]
}

// --- json-type-confusion ----------------------------------------------------

const JT: &str = "json-type-confusion";
const PROFILE: &str = r#"{"age": 30, "name": "hexe"}"#;

/// Integers are fine; another JSON type crashes (500) or is validated
/// (400); unparsable input is a 400 unless `invalid_500`.
fn typed(key: &'static str, crash: bool, invalid_500: bool) -> AppFactory {
    app(move |req, _ctx| {
        let v = req.json_raw(key).unwrap_or_default();
        let is_int = v.parse::<i64>().is_ok();
        let other_type = v.starts_with('"')
            || matches!(v.as_str(), "[]" | "{}" | "null" | "true" | "false")
            || v.parse::<f64>().is_ok();
        if is_int {
            Reply::ok("{\"ok\":true}").ctype("application/json")
        } else if other_type {
            if crash {
                Reply::new(500, "Internal Server Error").ctype("text/plain")
            } else {
                Reply::new(400, "{\"error\":\"must be an integer\"}").ctype("application/json")
            }
        } else if invalid_500 {
            Reply::new(500, "Internal Server Error").ctype("text/plain")
        } else {
            Reply::new(400, "{\"error\":\"invalid JSON\"}").ctype("application/json")
        }
    })
}

/// The `json-type-confusion` fixtures.
pub fn json_type_confusion() -> Vec<Fixture> {
    let req = || post_json("/app/1/api/profile", PROFILE, &[]);
    vec![
        Fixture::new(
            JT,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Low, Band::Firm))),
            req(),
            "age",
            typed("age", true, false),
        )
        .evidence(Evidence::Span("500")),
        Fixture::new(
            JT,
            "twin",
            Case::Twin,
            Expect::Quiet,
            req(),
            "age",
            typed("age", false, false),
        ),
        Fixture::new(
            JT,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            req(),
            "age",
            random_500(typed("age", false, false)),
        ),
        // Invalid JSON is a 500 for any input: already in the controls.
        Fixture::new(
            JT,
            "trap_invalid_json_500",
            Case::Trap("invalid-json-500"),
            Expect::Quiet,
            req(),
            "age",
            typed("age", true, true),
        ),
        Fixture::new(
            JT,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json(
                "/app/1/api/order",
                r#"{"order":{"items":[{"sku":"a1","qty": 2}]}}"#,
                &[],
            ),
            "qty",
            typed("qty", true, false),
        ),
        Fixture::new(
            JT,
            "var_content_type",
            Case::Variant("content-type"),
            Expect::Fire(None),
            with_body(
                "POST",
                "/app/1/api/profile",
                "application/vnd.x+json",
                PROFILE,
                &[],
            ),
            "age",
            typed("age", true, false),
        ),
    ]
}

// --- cache-key-candidate ----------------------------------------------------

const CK: &str = "cache-key-candidate";
const PAGE: &str = "/app/1/page";

fn cached(header: Option<(&'static str, &'static str)>, reflect: bool) -> AppFactory {
    app(move |req, _ctx| {
        let xfh = req.header("x-forwarded-host").unwrap_or_default();
        let body = if reflect {
            format!("<link href=\"//{xfh}/static/app.css\" rel=\"stylesheet\">")
        } else {
            "<link href=\"/static/app.css\" rel=\"stylesheet\">".to_owned()
        };
        let mut r = Reply::ok(body);
        if let Some((n, v)) = header {
            r = r.header(n, v);
        }
        r
    })
}

/// The `cache-key-candidate` fixtures.
pub fn cache_key_candidate() -> Vec<Fixture> {
    let req = || get(PAGE, &["X-Forwarded-Host: front.shop.test"]);
    let p = "X-Forwarded-Host";
    let case = |slug, case, expect, h, reflect| {
        Fixture::new(CK, slug, case, expect, req(), p, cached(h, reflect))
    };
    vec![
        case(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Low, Band::Tentative))),
            Some(("Cache-Control", "public, max-age=60")),
            true,
        )
        .evidence(Evidence::Span("hexeC4cheK3yProbe7")),
        case(
            "twin",
            Case::Twin,
            Expect::Quiet,
            Some(("Cache-Control", "no-store")),
            true,
        ),
        case(
            "trap_max_age_0",
            Case::Trap("max-age=0"),
            Expect::Quiet,
            Some(("Cache-Control", "max-age=0")),
            true,
        ),
        case(
            "trap_private",
            Case::Trap("private"),
            Expect::Quiet,
            Some(("Cache-Control", "private, max-age=60")),
            true,
        ),
        case(
            "trap_cache_without_reflection",
            Case::Trap("no-reflection"),
            Expect::Quiet,
            Some(("Cache-Control", "public, max-age=60")),
            false,
        ),
        // `Age` alone (no cacheable Cache-Control) is no lead (plan §14
        // nit); was the variant `var_age_only`.
        case(
            "trap_age_only",
            Case::Trap("age-only"),
            Expect::Quiet,
            Some(("Age", "12")),
            true,
        ),
        case(
            "var_x_cache_hit",
            Case::Variant("x-cache"),
            Expect::Fire(None),
            Some(("X-Cache", "HIT")),
            true,
        ),
        case(
            "var_header_case",
            Case::Variant("header-case"),
            Expect::Fire(None),
            Some(("CACHE-CONTROL", "PUBLIC, MAX-AGE=60")),
            true,
        ),
    ]
}

// --- boundary-input ---------------------------------------------------------

const BI: &str = "boundary-input";
const SEARCH: &str = "/app/1/search?q=hello";

/// A 500 (or `status`) for a value longer than 1000 bytes.
fn fragile(src: Src, status: u16) -> AppFactory {
    app(move |req, _ctx| {
        if src.get(req).unwrap_or_default().len() > 1000 {
            Reply::new(status, GENERIC_500)
        } else {
            Reply::ok(RESULTS)
        }
    })
}

/// The `boundary-input` fixtures.
pub fn boundary_input() -> Vec<Fixture> {
    let q = || Src::Query("q");
    vec![
        Fixture::new(
            BI,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Info, Band::Tentative))),
            get(SEARCH, &[]),
            "q",
            fragile(q(), 500),
        )
        .evidence(Evidence::Span("500")),
        Fixture::new(
            BI,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            fragile(q(), 413),
        ),
        Fixture::new(
            BI,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            random_500(app(|_req, _ctx| Reply::ok(RESULTS))),
        ),
        Fixture::new(
            BI,
            "trap_generic_error",
            Case::Trap("generic-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::new(500, GENERIC_500)),
        ),
        Fixture::new(
            BI,
            "trap_waf",
            Case::Trap("waf-block"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            waf(fragile(q(), 413), q()),
        ),
        Fixture::new(
            BI,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            get(SEARCH, &["Cookie: pref=hello"]),
            "pref",
            fragile(Src::Cookie("pref"), 500),
        ),
        Fixture::new(
            BI,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get(SEARCH, &["X-Hexe-Note: hello"]),
            "X-Hexe-Note",
            fragile(Src::Header("X-Hexe-Note"), 500),
        ),
        Fixture::new(
            BI,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json("/app/1/search", r#"{"filter":{"meta":{"q":"hello"}}}"#, &[]),
            "q",
            fragile(Src::Json("q"), 500),
        ),
        Fixture::new(
            BI,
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
            fragile(Src::Form("q"), 500),
        ),
    ]
}

mod path_traversal_tests {
    crate::fixture_tests!("path-traversal"; tp, var_two_shapes_certain, twin,
        trap_quoted_error, trap_generic_error, trap_waf, var_encoded, var_header,
        adv_trap_quoted_file_echo, adv_var_same_file_twice_firm);
    crate::standard_tests!("path-traversal");
}

mod json_type_confusion_tests {
    crate::fixture_tests!("json-type-confusion"; tp, twin, trap_random_500,
        trap_invalid_json_500, var_nested_json, var_content_type,
        adv_var_bom, adv_var_array_text_plain, adv_trap_two_500s_in_a_row,
        adv_var_booleans_only, adv_var_floats_only);
    crate::standard_tests!("json-type-confusion");
}

mod cache_key_candidate_tests {
    crate::fixture_tests!("cache-key-candidate"; tp, twin, trap_max_age_0, trap_private,
        trap_cache_without_reflection, trap_age_only, var_x_cache_hit, var_header_case,
        adv_trap_public_and_private, adv_trap_no_cache, adv_trap_private_second_line,
        adv_var_s_maxage, adv_var_max_age_0_s_maxage,
        adv_trap_x_cache_miss_alone, adv_trap_age_alone);
    crate::standard_tests!("cache-key-candidate");
}

mod boundary_input_tests {
    crate::fixture_tests!("boundary-input"; tp, twin, trap_random_500, trap_generic_error,
        trap_waf, var_cookie, var_header, var_nested_json, var_content_type,
        adv_trap_two_500s_in_a_row, adv_trap_500_burst);
    crate::standard_tests!("boundary-input");
}
