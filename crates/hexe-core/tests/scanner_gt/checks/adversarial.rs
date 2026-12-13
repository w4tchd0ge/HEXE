//! Adversarial SC1 cases written by QA in Phase 4, independent of the
//! implementation (plan §2 asks for "each relevant trap"; these are the
//! ones the first catalogue did not have). Every slug starts with `adv_`
//! and is listed in its check's `fixture_tests!` block, so it runs, is
//! scored and is covered by `catalogue_matches` like any other fixture.
//!
//! FP traps: a marker or error text that shows up on some responses
//! whatever the input; contradictory or split cache headers; two 500s in a
//! row on a probe and the request after it; a slow-but-consistent baseline;
//! a response cut at the size limit whose kept prefix is identical.
//! FN variants: reflection split across chunks or gzip-encoded; JSON with a
//! BOM or a top-level array sent as `text/plain`; `s-maxage`; a stalled
//! baseline sample; a slow baseline plus a real delay; a callback recorded
//! while the response is still being written or shortly after it; the
//! marker host after a userinfo part.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use hexe_core::findings::Severity;
use hexe_core::oast::InteractionKind;

use crate::apps::{GENERIC_500, RESULTS};
use crate::fixture::{
    app, get, grade, post_json, with_body, AppFactory, Band, Case, Evidence, Expect, Fixture,
};
use crate::req::{find, Req, Src};
use crate::server::{Ctx, OastMode, Reply};

fn page(v: &str) -> String {
    format!("<html><body><p>Results for {v}</p></body></html>")
}

/// A page long and repetitive enough that deflate really compresses it
/// (a short body is stored verbatim inside the gzip member).
fn long_page(v: &str) -> String {
    let filler = "<li>Lorem ipsum dolor sit amet</li>".repeat(60);
    format!("<html><body><ul>{filler}</ul><p>Results for {v}</p><ul>{filler}</ul></body></html>")
}

/// Asserts that gzip really hides `text` (the fixture would test nothing
/// if the plain bytes survived compression).
fn gz_hides(body: &str, text: &str) -> Reply {
    let r = Reply::ok(body.to_owned()).gzip();
    if let crate::server::Body::Bytes(b) = &r.body {
        assert!(
            find(b, text.as_bytes()).is_none(),
            "HARNESS ERROR: gzip left {text:?} readable"
        );
    }
    r
}

/// True on every other response (the first, the baseline, is "off").
fn odd(ctx: &Ctx) -> bool {
    ctx.seq.load(Ordering::SeqCst) % 2 == 1
}

// --- reflected-input --------------------------------------------------------

/// `reflected-input` adversarial cases.
pub fn reflected_input() -> Vec<Fixture> {
    const RI: &str = "reflected-input";
    const SEARCH: &str = "/app/1/search?q=hello";
    vec![
        // A "trending searches" box shows the marker on every other response
        // whatever was sent; the input itself is never echoed. The baseline
        // (first response) does not have it, so a baseline-only guard misses
        // it — the controls do show it.
        Fixture::new(
            RI,
            "adv_trap_marker_sometimes",
            Case::Trap("marker-sometimes"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, ctx| {
                let aside = if odd(ctx) {
                    "<aside>Trending: hexeR3Fl3ct0rZ9</aside>"
                } else {
                    "<aside>Trending: shoes</aside>"
                };
                Reply::ok(format!("<p>No results.</p>{aside}"))
            }),
        ),
        // The raw echo, chunked with a chunk boundary inside the marker. A
        // real echo, so it must grade firm like the TP (not a diff-only lead);
        // the span starts at the marker's first raw piece.
        Fixture::new(
            RI,
            "adv_var_chunked_split",
            Case::Variant("chunked"),
            Expect::Fire(Some(grade(Severity::Info, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            app(|req, _ctx| {
                let body = page(&req.query("q").unwrap_or_default());
                let cut = find(body.as_bytes(), b"R3Fl").map_or(body.len() / 2, |i| i + 2);
                Reply::ok(body).chunked_at(&[cut])
            }),
        )
        .evidence(Evidence::Span("hexeR3")),
        // A WAF blocks every non-alphanumeric value: only the plain marker
        // gets through and is echoed raw.
        Fixture::new(
            RI,
            "adv_var_waf_specials",
            Case::Variant("waf-specials"),
            Expect::Fire(Some(grade(Severity::Info, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            crate::apps::waf(
                app(|req, _ctx| Reply::ok(page(&req.query("q").unwrap_or_default()))),
                Src::Query("q"),
            ),
        )
        .evidence(Evidence::Span("hexeR3Fl3ct0rZ9")),
        // `Content-Encoding: gzip` declared over a plain body (a misconfigured
        // server): the body does not decode, so it is judged as sent.
        Fixture::new(
            RI,
            "adv_var_bogus_gzip_header",
            Case::Variant("bogus-encoding"),
            Expect::Fire(Some(grade(Severity::Info, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            app(|req, _ctx| {
                Reply::ok(page(&req.query("q").unwrap_or_default()))
                    .header("Content-Encoding", "gzip")
            }),
        ),
        // A gzip body that decodes past the judge cap (9 MiB of `A`, the
        // echo at the end): a cut body is not judged.
        Fixture::new(
            RI,
            "adv_trap_gzip_past_cap",
            Case::Trap("decode-cap"),
            Expect::Inconclusive,
            get(SEARCH, &["Accept-Encoding: gzip"]),
            "q",
            app(|req, _ctx| {
                let mut body = "A".repeat(9 << 20);
                body.push_str(&page(&req.query("q").unwrap_or_default()));
                Reply::ok(body).gzip()
            }),
        ),
        // The raw echo, gzip-encoded on the wire (a browser sees it raw):
        // firm like the TP.
        Fixture::new(
            RI,
            "adv_var_gzip",
            Case::Variant("gzip"),
            Expect::Fire(Some(grade(Severity::Info, Band::Firm))),
            get(SEARCH, &["Accept-Encoding: gzip"]),
            "q",
            app(|req, _ctx| gz_hides(&long_page(&req.query("q").unwrap_or_default()), "R3Fl3ct")),
        ),
    ]
}

/// `reflection-context` adversarial cases.
pub fn reflection_context() -> Vec<Fixture> {
    vec![
        // QA-2601: the value echoed raw inside a JSON string of an
        // `application/json` response: syntax characters are data there.
        Fixture::new(
            "reflection-context",
            "adv_trap_json_response",
            Case::Trap("json-response"),
            Expect::Quiet,
            post_json("/app/1/api/profile", r#"{"name":"hello"}"#, &[]),
            "name",
            app(|req, _ctx| {
                let v = req.json("name").unwrap_or_default();
                Reply::ok(format!("{{\"name\":\"{v}\"}}")).ctype("application/json")
            }),
        ),
        Fixture::new(
            "reflection-context",
            "adv_var_chunked_split",
            Case::Variant("chunked"),
            Expect::Fire(None),
            get("/app/1/search?q=hello", &[]),
            "q",
            app(|req, _ctx| {
                let body = page(&req.query("q").unwrap_or_default());
                let cut = find(body.as_bytes(), b"Rfx7").map_or(body.len() / 2, |i| i + 2);
                Reply::ok(body).chunked_at(&[cut])
            }),
        ),
        Fixture::new(
            "reflection-context",
            "adv_var_gzip",
            Case::Variant("gzip"),
            Expect::Fire(None),
            get("/app/1/search?q=hello", &["Accept-Encoding: gzip"]),
            "q",
            app(|req, _ctx| gz_hides(&long_page(&req.query("q").unwrap_or_default()), "Rfx7Ctx")),
        ),
        // SC1 review nit: the page shows the value twice: inside `<b>…</b>`
        // with the single quote stripped, and in a `<pre>` with `<`, `>` and
        // `"` encoded but `'` left raw. The `'` class is reflected (the
        // `<pre>` copy), but the `<` after its marker belongs to `</b>`, not
        // to the payload: only the classes whose own character lands raw
        // after the marker (`<>`, `"`) are raised to medium. Graded per class
        // in `reflection_context_raise_is_per_class`.
        Fixture::new(
            "reflection-context",
            "adv_var_quote_stripped_in_bold",
            Case::Variant("quote-stripped-in-bold"),
            Expect::Fire(None),
            get("/app/1/search?q=hello", &[]),
            "q",
            app(|req, _ctx| {
                let v = req.query("q").unwrap_or_default();
                let bold = v.replace('\'', "");
                let pre = v
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace('"', "&quot;");
                Reply::ok(format!(
                    "<html><body><b>{bold}</b>\n<pre>{pre}</pre></body></html>"
                ))
                .ctype("text/html")
            }),
        ),
    ]
}

// --- error dialects ---------------------------------------------------------

const SQL_ERR: &str = "You have an error in your SQL syntax; check the manual that corresponds \
     to your MySQL server version for the right syntax to use near 'x' at line 1";
const ST_ERR: &str = "Traceback (most recent call last):\n  File \"/srv/app/views.py\", line 12, \
     in search\n    rows = parse(q)\nValueError: unbalanced input";

/// `error-dialect-sql` adversarial cases.
pub fn error_dialect_sql() -> Vec<Fixture> {
    vec![
        // The error text is already in the baseline (a quoting help page)
        // and the page echoes the input, so the length changes with every
        // probe: the signature is not new and must not count (plan §4:
        // `new_only`).
        Fixture::new(
            "error-dialect-sql",
            "adv_trap_quoted_error_echo",
            Case::Trap("quoted-error+echo"),
            Expect::Quiet,
            get("/app/1/search?q=hello", &[]),
            "q",
            quoting_echo(Src::Query("q"), SQL_ERR, "text/html"),
        ),
        // Every page carries a help footer quoting the SQL error; input with
        // quote characters gets a 400 validation page (so `diff` fires on
        // the status). The error text is old news: `new_only` must drop it.
        Fixture::new(
            "error-dialect-sql",
            "adv_trap_quoted_error_validation",
            Case::Trap("quoted-error+validation"),
            Expect::Quiet,
            get("/app/1/search?q=hello", &[]),
            "q",
            app(|req, _ctx| {
                let v = req.query("q").unwrap_or_default();
                let footer =
                    format!("<footer>Seen <code>{SQL_ERR}</code>? Contact support.</footer>");
                if v.chars().any(|c| "'\"\\)".contains(c)) {
                    Reply::new(
                        400,
                        format!("<p>Invalid characters in your search.</p>{footer}"),
                    )
                } else {
                    Reply::ok(format!("{RESULTS}{footer}"))
                }
            }),
        ),
        // A rotating "known issues" banner quotes the SQL error on every other
        // response whatever the input (status 200, no input used).
        Fixture::new(
            "error-dialect-sql",
            "adv_trap_error_sometimes",
            Case::Trap("error-sometimes"),
            Expect::Quiet,
            get("/app/1/search?q=hello", &[]),
            "q",
            app(|_req, ctx| {
                if odd(ctx) {
                    Reply::ok(format!(
                        "{RESULTS}<aside>Known issue: <code>{SQL_ERR}</code></aside>"
                    ))
                } else {
                    Reply::ok(RESULTS)
                }
            }),
        ),
    ]
}

/// A help page that always quotes `quoted` and also echoes the input (so
/// the page length follows the value): the error text is in the baseline.
fn quoting_echo(src: Src, quoted: &'static str, ctype: &'static str) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        Reply::ok(format!(
            "<h2>Troubleshooting</h2><pre>{quoted}</pre><p>You searched for: {v}</p>"
        ))
        .ctype(ctype)
    })
}

/// `error-dialect-stacktrace` adversarial cases.
pub fn error_dialect_stacktrace() -> Vec<Fixture> {
    vec![
        // The family's error, gzip-encoded on the wire.
        Fixture::new(
            "error-dialect-stacktrace",
            "adv_var_gzip",
            Case::Variant("gzip"),
            Expect::Fire(None),
            get("/app/1/search?q=hello", &["Accept-Encoding: gzip"]),
            "q",
            app(|req, _ctx| {
                let v = req.query("q").unwrap_or_default();
                let filler = "<li>Lorem ipsum dolor sit amet</li>".repeat(60);
                if v.chars().any(|c| "'\"{[(%".contains(c)) {
                    let mut r = gz_hides(
                        &format!("<ul>{filler}</ul><pre>{ST_ERR}</pre>"),
                        "Traceback",
                    );
                    r.status = 500;
                    r
                } else {
                    gz_hides(&format!("<ul>{filler}</ul>{RESULTS}"), "Traceback")
                }
            }),
        ),
    ]
}

/// `path-traversal` adversarial cases.
pub fn path_traversal() -> Vec<Fixture> {
    vec![
        // A docs page that always quotes passwd lines and echoes the name
        // (plan §4: the file-content signature is `new_only`).
        Fixture::new(
            "path-traversal",
            "adv_trap_quoted_file_echo",
            Case::Trap("quoted-error+echo"),
            Expect::Quiet,
            get("/app/1/file?name=report.pdf", &[]),
            "name",
            quoting_echo(
                Src::Query("name"),
                "root:x:0:0:root:/root:/bin/bash",
                "text/html",
            ),
        ),
        // SC1 review nit: both shapes read the *same* file (any value with
        // the traversal marker returns passwd). Two payloads matching one
        // file marker are one finding seen twice, not two independent
        // reads: it stays firm; `certain` needs two distinct file markers
        // (`files::var_two_shapes_certain`).
        Fixture::new(
            "path-traversal",
            "adv_var_same_file_twice_firm",
            Case::Variant("same-file-twice"),
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get("/app/1/file?name=report.pdf", &[]),
            "name",
            app(|req, _ctx| {
                if req
                    .query("name")
                    .unwrap_or_default()
                    .contains("hexeTRAVERSAL_SHAPE")
                {
                    Reply::ok(
                        "root:x:0:0:root:/root:/bin/bash\ndaemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin\n",
                    )
                    .ctype("text/plain")
                } else {
                    Reply::ok("<html><body>document not found</body></html>")
                }
            }),
        ),
    ]
}

// --- cache-key-candidate ----------------------------------------------------

/// The reflected `X-Forwarded-Host` page with these response headers.
fn cached_with(headers: &'static [(&'static str, &'static str)]) -> AppFactory {
    app(move |req: &Req, _ctx| {
        let xfh = req.header("x-forwarded-host").unwrap_or_default();
        let mut r = Reply::ok(format!(
            "<link href=\"//{xfh}/static/app.css\" rel=\"stylesheet\">"
        ));
        for (n, v) in headers {
            r = r.header(n, *v);
        }
        r
    })
}

/// `cache-key-candidate` adversarial cases.
pub fn cache_key_candidate() -> Vec<Fixture> {
    const CK: &str = "cache-key-candidate";
    let req = || get("/app/1/page", &["X-Forwarded-Host: front.shop.test"]);
    let p = "X-Forwarded-Host";
    let case = |slug, case, expect, h: &'static [(&'static str, &'static str)]| {
        Fixture::new(CK, slug, case, expect, req(), p, cached_with(h))
    };
    vec![
        // `private` wins over `public` for a shared cache.
        case(
            "adv_trap_public_and_private",
            Case::Trap("public+private"),
            Expect::Quiet,
            &[("Cache-Control", "public, private, max-age=60")],
        ),
        // `no-cache`: a shared cache must revalidate every use (same as the
        // plan's `max-age=0` trap).
        case(
            "adv_trap_no_cache",
            Case::Trap("no-cache"),
            Expect::Quiet,
            &[("Cache-Control", "public, no-cache, max-age=60")],
        ),
        // `private` in a second Cache-Control field line (RFC 9110 §5.3: the
        // lines combine into one list).
        case(
            "adv_trap_private_second_line",
            Case::Trap("private-second-line"),
            Expect::Quiet,
            &[
                ("Cache-Control", "public, max-age=60"),
                ("Cache-Control", "private"),
            ],
        ),
        // `s-maxage` alone: explicitly cacheable by shared caches.
        case(
            "adv_var_s_maxage",
            Case::Variant("s-maxage"),
            Expect::Fire(None),
            &[("Cache-Control", "s-maxage=300")],
        ),
        // `max-age=0` for browsers but `s-maxage=600` for shared caches.
        case(
            "adv_var_max_age_0_s_maxage",
            Case::Variant("max-age=0+s-maxage"),
            Expect::Fire(None),
            &[("Cache-Control", "max-age=0, s-maxage=600")],
        ),
        // SC1 review nit: a cache *miss* says nothing about whether the
        // response is kept; with no cacheable Cache-Control it is no lead.
        case(
            "adv_trap_x_cache_miss_alone",
            Case::Trap("x-cache-miss-alone"),
            Expect::Quiet,
            &[("X-Cache", "MISS")],
        ),
        // SC1 review nit: an `Age` field alone (no cacheable Cache-Control)
        // is no lead either.
        case(
            "adv_trap_age_alone",
            Case::Trap("age-alone"),
            Expect::Quiet,
            &[("Age", "120")],
        ),
    ]
}

// --- json-type-confusion / boundary-input -------------------------------------

/// Integers are fine; another JSON type crashes (500). Mirrors
/// `files::typed` with `crash = true`.
fn crashes_on_type(key: &'static str) -> AppFactory {
    app(move |req, _ctx| {
        let v = req.json_raw(key).unwrap_or_default();
        if v.parse::<i64>().is_ok() {
            Reply::ok("{\"ok\":true}").ctype("application/json")
        } else if v.starts_with('"')
            || matches!(v.as_str(), "[]" | "{}" | "null" | "true" | "false")
            || v.parse::<f64>().is_ok()
        {
            Reply::new(500, "Internal Server Error").ctype("text/plain")
        } else {
            Reply::new(400, "{\"error\":\"invalid JSON\"}").ctype("application/json")
        }
    })
}

/// `200 {"ok":true}` for every value but those `crash` picks, which get a
/// plain 500.
fn crashes_only_on(key: &'static str, crash: fn(&str) -> bool) -> AppFactory {
    app(move |req, _ctx| {
        let v = req.json_raw(key).unwrap_or_default();
        if crash(&v) {
            Reply::new(500, "Internal Server Error").ctype("text/plain")
        } else {
            Reply::ok("{\"ok\":true}").ctype("application/json")
        }
    })
}

/// A generic 500 on the `first`-th and the next request after the
/// template's value changes (1-based count of requests whose value differs
/// from `original`), the plain page otherwise: two "random" 500s in a row
/// that do not depend on the value.
pub fn two_500s(src: Src, original: &'static str, first: usize, ok: Reply) -> AppFactory {
    n_500s(src, original, first, 2, ok)
}

/// `count` generic 500s in a row from the `first`-th changed-value request.
pub fn n_500s(
    src: Src,
    original: &'static str,
    first: usize,
    count: usize,
    ok: Reply,
) -> AppFactory {
    Arc::new(move || {
        let n = Arc::new(AtomicUsize::new(0));
        let (src, ok) = (src.clone(), ok.clone());
        Arc::new(move |req: &Req, _ctx: &Ctx| {
            let v = src.get(req).unwrap_or_default();
            if v == original {
                return ok.clone();
            }
            let k = n.fetch_add(1, Ordering::SeqCst) + 1;
            if (first..first + count).contains(&k) {
                Reply::new(500, GENERIC_500)
            } else {
                ok.clone()
            }
        })
    })
}

/// `json-type-confusion` adversarial cases.
pub fn json_type_confusion() -> Vec<Fixture> {
    const JT: &str = "json-type-confusion";
    const PROFILE: &str = r#"{"age": 30, "name": "hexe"}"#;
    vec![
        // SC1 review R2: the field accepts every type but booleans (the
        // `true` payload, fifth in the list). The run must reach it within
        // the check's budget (20) and fire.
        Fixture::new(
            JT,
            "adv_var_booleans_only",
            Case::Variant("booleans-only"),
            Expect::Fire(None),
            post_json("/app/1/api/profile", PROFILE, &[]),
            "age",
            crashes_only_on("age", |v| matches!(v, "true" | "false")),
        ),
        // SC1 review R2: the field crashes only on a float (the `1.5`
        // payload, last in the list).
        Fixture::new(
            JT,
            "adv_var_floats_only",
            Case::Variant("floats-only"),
            Expect::Fire(None),
            post_json("/app/1/api/profile", PROFILE, &[]),
            "age",
            crashes_only_on("age", |v| {
                v.parse::<i64>().is_err() && v.parse::<f64>().is_ok()
            }),
        ),
        // A UTF-8 BOM before the JSON (some clients send one).
        Fixture::new(
            JT,
            "adv_var_bom",
            Case::Variant("bom"),
            Expect::Fire(None),
            post_json("/app/1/api/profile", &format!("\u{feff}{PROFILE}"), &[]),
            "age",
            crashes_on_type("age"),
        ),
        // A top-level array, declared as text/plain.
        Fixture::new(
            JT,
            "adv_var_array_text_plain",
            Case::Variant("array-text-plain"),
            Expect::Fire(None),
            with_body(
                "POST",
                "/app/1/api/profile",
                "text/plain",
                r#"[{"age": 30, "name": "hexe"}]"#,
                &[],
            ),
            "age",
            crashes_on_type("age"),
        ),
        // Two value-independent 500s in a row on the first probe and the
        // request after it.
        Fixture::new(
            JT,
            "adv_trap_two_500s_in_a_row",
            Case::Trap("two-500s"),
            Expect::Quiet,
            post_json("/app/1/api/profile", PROFILE, &[]),
            "age",
            two_500s(
                Src::Json("age"),
                "30",
                TWO_500S_FIRST,
                Reply::new(400, "{\"error\":\"must be an integer\"}").ctype("application/json"),
            ),
        ),
    ]
}

/// Which changed-value request gets the first of the two 500s. The probe
/// order (controls first, then probes) is read from the server log in
/// `two_500s_hit_a_probe_and_its_repeat`, which fails if this stops
/// landing on a probe.
pub const TWO_500S_FIRST: usize = 3;

/// `boundary-input` adversarial cases.
pub fn boundary_input() -> Vec<Fixture> {
    vec![
        // A burst: three value-independent 500s from the probe on, so the
        // confirm round's control is a 500 too and must join the noise.
        Fixture::new(
            "boundary-input",
            "adv_trap_500_burst",
            Case::Trap("500-burst"),
            Expect::Quiet,
            get("/app/1/search?q=hello", &[]),
            "q",
            n_500s(
                Src::Query("q"),
                "hello",
                TWO_500S_FIRST,
                3,
                Reply::ok(RESULTS),
            ),
        ),
        Fixture::new(
            "boundary-input",
            "adv_trap_two_500s_in_a_row",
            Case::Trap("two-500s"),
            Expect::Quiet,
            get("/app/1/search?q=hello", &[]),
            "q",
            two_500s(Src::Query("q"), "hello", TWO_500S_FIRST, Reply::ok(RESULTS)),
        ),
    ]
}

// --- time-blind / time-delay ------------------------------------------------

/// The marker every time check's benign shape contains.
const MARKER: &str = "hexeTIMING_DELAY";
/// The time checks' fixture scale (see `timing::SCALE`, QA-2605).
const SCALE: f64 = crate::checks::timing::SCALE;
/// The shipped 5000 ms threshold (unscaled).
const THRESHOLD_MS: f64 = 5_000.0;

/// Adversarial cases for one time check.
pub fn timing(check: &'static str) -> Vec<Fixture> {
    const SEARCH: &str = "/app/1/search?q=hello";
    let marked = |req: &Req| req.query("q").unwrap_or_default().contains(MARKER);
    vec![
        // Slow for everyone (2x the threshold) with a ±10 % seeded spread;
        // the marker adds nothing.
        Fixture::new(
            check,
            "adv_trap_slow_spread_baseline",
            Case::Trap("slow-spread"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, ctx| {
                let ms = 2.0 * THRESHOLD_MS * (1.0 + 0.1 * ctx.signed_unit());
                Reply::ok(RESULTS).delayed(ctx.ms(ms))
            }),
        )
        .scale(SCALE),
        // Consistently slow (1x the threshold) and the marker adds 3x the
        // threshold on top: a real delay over a slow baseline.
        Fixture::new(
            check,
            "adv_var_slow_baseline_plus_delay",
            Case::Variant("slow-plus-delay"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            app(move |req, ctx| {
                let extra = if marked(req) { 3.0 * THRESHOLD_MS } else { 0.0 };
                Reply::ok(RESULTS).delayed(ctx.ms(THRESHOLD_MS + extra))
            }),
        )
        .scale(SCALE),
        // The very first request (the baseline) stalls once by 1.6x the
        // threshold; marked requests are delayed 3x the threshold. A single
        // slow baseline sample must not hide a real delay.
        Fixture::new(
            check,
            "adv_var_baseline_stalled_once",
            Case::Variant("baseline-stalled"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            app(move |req, ctx| {
                let r = Reply::ok(RESULTS);
                if marked(req) {
                    r.delayed(ctx.ms(3.0 * THRESHOLD_MS))
                } else if ctx.seq.load(Ordering::SeqCst) == 0 {
                    r.delayed(ctx.ms(1.6 * THRESHOLD_MS))
                } else {
                    r
                }
            }),
        )
        .scale(SCALE),
        // A noisy baseline (unmarked requests alternate 0.1x / 0.9x the
        // threshold) under a real 3x delay: it fires, lowered to tentative
        // (plan §4 "lowered to tentative by a baseline with high variance").
        Fixture::new(
            check,
            "adv_var_noisy_baseline_tentative",
            Case::Variant("noisy-baseline"),
            Expect::Fire(Some(grade(Severity::High, Band::Tentative))),
            get(SEARCH, &[]),
            "q",
            app(move |req, ctx| {
                let r = Reply::ok(RESULTS);
                if marked(req) {
                    r.delayed(ctx.ms(3.0 * THRESHOLD_MS))
                } else if ctx.seq.load(Ordering::SeqCst) % 2 == 0 {
                    r.delayed(ctx.ms(0.1 * THRESHOLD_MS))
                } else {
                    r.delayed(ctx.ms(0.9 * THRESHOLD_MS))
                }
            }),
        )
        .scale(SCALE),
        // SC1 review R1: marked requests are delayed by the threshold (plus
        // 5 %, 25 ms once scaled, so loopback scheduling noise cannot push a real
        // run under it: exactly-the-threshold is held by the matcher unit
        // test on synthetic timings) over a quiet baseline whose jitter
        // (unmarked requests alternate 0 / 0.08x the threshold) is within
        // the matcher's tolerance. The old slowest-baseline rule misses it
        // (1.05 - 0.08 < 1); comparing with the fastest sample fires.
        Fixture::new(
            check,
            "adv_var_delay_exactly_threshold",
            Case::Variant("exact-threshold"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            app(move |req, ctx| {
                let r = Reply::ok(RESULTS);
                if marked(req) {
                    r.delayed(ctx.ms(1.05 * THRESHOLD_MS))
                } else if ctx.seq.load(Ordering::SeqCst) % 2 == 1 {
                    r.delayed(ctx.ms(0.08 * THRESHOLD_MS))
                } else {
                    r
                }
            }),
        )
        .scale(SCALE),
        // SC1 review R1: the baseline (first request) stalls once by 1.6x
        // the threshold and nothing is delayed after. The run cannot tell a
        // delay from the noise: inconclusive, never "not matched".
        Fixture::new(
            check,
            "adv_trap_baseline_stalled_no_delay",
            Case::Trap("baseline-stalled-no-delay"),
            Expect::InconclusiveBecause("baseline too noisy"),
            get(SEARCH, &[]),
            "q",
            app(move |_req, ctx| {
                let r = Reply::ok(RESULTS);
                if ctx.seq.load(Ordering::SeqCst) == 0 {
                    r.delayed(ctx.ms(1.6 * THRESHOLD_MS))
                } else {
                    r
                }
            }),
        )
        .scale(SCALE),
        // SC1 review R1: every request alternates 0 / 1.2x the threshold,
        // the marker changes nothing: a baseline wider than the threshold
        // ends inconclusive.
        Fixture::new(
            check,
            "adv_trap_noisy_baseline_no_delay",
            Case::Trap("noisy-baseline-no-delay"),
            Expect::InconclusiveBecause("baseline too noisy"),
            get(SEARCH, &[]),
            "q",
            app(move |_req, ctx| {
                let r = Reply::ok(RESULTS);
                if ctx.seq.load(Ordering::SeqCst) % 2 == 1 {
                    r.delayed(ctx.ms(1.2 * THRESHOLD_MS))
                } else {
                    r
                }
            }),
        )
        .scale(SCALE),
        // One stalled sample, but the second marked request rather than the
        // first (the shipped trap stalls the first).
        Fixture::new(
            check,
            "adv_trap_stalled_second",
            Case::Trap("stalled-second"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            Arc::new(move || {
                let n = Arc::new(AtomicUsize::new(0));
                Arc::new(move |req: &Req, ctx: &Ctx| {
                    let r = Reply::ok(RESULTS);
                    if marked(req) && n.fetch_add(1, Ordering::SeqCst) == 1 {
                        r.delayed(ctx.ms(3.0 * THRESHOLD_MS))
                    } else {
                        r
                    }
                })
            }),
        )
        .scale(SCALE),
    ]
}

// --- oob-interaction --------------------------------------------------------

/// `oob-interaction` adversarial cases.
pub fn oob_interaction() -> Vec<Fixture> {
    const OOB: &str = "oob-interaction";
    const FETCH: &str = "/app/1/fetch?url=https://cdn.shop.test/a.png";
    const BOTH: &[InteractionKind] = &[InteractionKind::Dns, InteractionKind::Http];
    vec![
        // The callback is recorded the moment the probe arrives, but the
        // response is written 300 ms later: the interaction is older than
        // the end of the exchange, never older than the send.
        Fixture::new(
            OOB,
            "adv_var_callback_during_response",
            Case::Variant("callback-at-probe-time"),
            Expect::Fire(None),
            get(FETCH, &[]),
            "url",
            app(|req, ctx| {
                ctx.oast_react(req);
                Reply::ok("<p>preview generated</p>").delayed(std::time::Duration::from_millis(300))
            }),
        )
        .oast(OastMode::Prompt(BOTH))
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1")
        .evidence(Evidence::Oast),
        // The Oracle server's clock runs 5 s behind ours: the interaction is
        // stamped before the probe by our clock, yet it answers the probe.
        Fixture::new(
            OOB,
            "adv_var_oracle_clock_behind",
            Case::Variant("clock-skew"),
            Expect::Fire(None),
            get(FETCH, &[]),
            "url",
            app(|req, ctx| {
                ctx.oast_react(req);
                Reply::ok("<p>preview generated</p>")
            }),
        )
        .oast(OastMode::At(-5))
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1"),
        // The callback arrives 300 ms after the response, inside the wait.
        Fixture::new(
            OOB,
            "adv_var_callback_after_response",
            Case::Variant("callback-after-response"),
            Expect::Fire(None),
            get(FETCH, &[]),
            "url",
            app(|req, ctx| {
                ctx.oast_react(req);
                Reply::ok("<p>preview queued</p>")
            }),
        )
        .oast(OastMode::After(300))
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1")
        .evidence(Evidence::Oast),
    ]
}

// --- open-redirect ----------------------------------------------------------

/// The marker host of an open-redirect probe value, or the value itself.
fn host_of(v: &str) -> String {
    let rest = v
        .trim_start_matches("https:")
        .trim_start_matches("http:")
        .trim_start_matches(['/', '\\']);
    rest.split(['/', '?', '#', '\\'])
        .next()
        .unwrap_or(rest)
        .to_owned()
}

/// `open-redirect` adversarial cases.
pub fn open_redirect() -> Vec<Fixture> {
    const OR: &str = "open-redirect";
    const LOGIN: &str = "/app/1/login?next=/home";
    let to = |f: fn(&str) -> String| {
        app(move |req, _ctx| {
            let v = req.query("next").unwrap_or_default();
            Reply::new(302, "").header("Location", f(&host_of(&v)))
        })
    };
    vec![
        // The marker host as userinfo: the browser goes to shop.test.
        Fixture::new(
            OR,
            "adv_trap_marker_in_userinfo",
            Case::Trap("userinfo"),
            Expect::Quiet,
            get(LOGIN, &[]),
            "next",
            to(|h| format!("https://{h}@shop.test/home")),
        ),
        // The marker host as a label under the own domain.
        Fixture::new(
            OR,
            "adv_trap_marker_as_own_subdomain",
            Case::Trap("own-subdomain"),
            Expect::Quiet,
            get(LOGIN, &[]),
            "next",
            to(|h| format!("https://{h}.shop.test/home")),
        ),
        // The app strips the scheme and slashes and redirects to what is
        // left: a relative path on the own host, not the marker host.
        Fixture::new(
            OR,
            "adv_trap_scheme_stripped_relative",
            Case::Trap("relative"),
            Expect::Quiet,
            get(LOGIN, &[]),
            "next",
            to(|h| format!("{h}/home")),
        ),
        // The own host as userinfo, the marker host as the real authority.
        Fixture::new(
            OR,
            "adv_var_marker_after_userinfo",
            Case::Variant("after-userinfo"),
            Expect::Fire(None),
            get(LOGIN, &[]),
            "next",
            to(|h| format!("https://shop.test@{h}/home")),
        ),
    ]
}

// --- identifier-enumeration -------------------------------------------------

/// `identifier-enumeration` adversarial cases.
pub fn identifier_enumeration() -> Vec<Fixture> {
    vec![
        // QA-2604: the original is a successful sign-in (302 into the
        // account); any unknown user differs from it.
        Fixture::new(
            "identifier-enumeration",
            "adv_trap_successful_login_template",
            Case::Trap("success-template"),
            Expect::Quiet,
            crate::fixture::post_form("/app/1/login", "username=alice&password=right", &[]),
            "username",
            app(|req, _ctx| {
                if Src::Form("username").get(req).as_deref() == Some("alice") {
                    Reply::new(302, "").header("Location", "/account")
                } else {
                    Reply::new(401, "<p>Invalid username or password.</p>")
                }
            }),
        ),
    ]
}

// --- session-not-enforced ---------------------------------------------------

/// `session-not-enforced` adversarial cases.
pub fn session_not_enforced() -> Vec<Fixture> {
    // 8 KiB of shared navigation before the part that differs; the client
    // keeps only 4 KiB, so the kept prefix of the signed-in page and of the
    // (200, soft) sign-in page is byte-identical.
    vec![Fixture::new(
        "session-not-enforced",
        "adv_trap_truncated_identical",
        Case::Trap("truncated-identical"),
        Expect::NoIssue,
        get("/app/1/account", &["Cookie: session=abc123; theme=dark"]),
        "session",
        app(|req, _ctx| {
            let nav = format!("<nav>{}</nav>", "<a href=\"/c\">category</a>".repeat(320));
            let tail = if req.cookie("session").as_deref() == Some("abc123") {
                "<h1>Account</h1><p>Signed in as alice · <a href=\"/logout\">Log out</a></p>"
            } else {
                "<h1>Sign in</h1><form action=\"/login\"><input name=\"user\"></form>"
            };
            Reply::ok(format!("<html><body>{nav}{tail}</body></html>"))
        }),
    )
    .client_cap(4096)]
}

/// Every adversarial fixture.
pub fn all() -> Vec<Fixture> {
    let mut v = reflected_input();
    v.extend(reflection_context());
    v.extend(error_dialect_sql());
    v.extend(error_dialect_stacktrace());
    v.extend(path_traversal());
    v.extend(cache_key_candidate());
    v.extend(json_type_confusion());
    v.extend(boundary_input());
    v.extend(timing("time-blind"));
    v.extend(timing("time-delay"));
    v.extend(oob_interaction());
    v.extend(open_redirect());
    v.extend(session_not_enforced());
    v.extend(identifier_enumeration());
    v
}

// --- standalone -------------------------------------------------------------

/// JSON nested far beyond any sane cap, as `application/json` and as
/// `text/plain`: discovery must return promptly without panicking (stack
/// overflow included), and a shallow sibling value is still found.
#[test]
fn deeply_nested_json_is_bounded() {
    use hexe_core::http::HttpMessage;
    use hexe_core::insertion::{discover_with, DiscoverOptions};
    for depth in [64usize, 1_000, 100_000] {
        let mut body = String::from("{\"top\":\"hello\",\"deep\":");
        body.push_str(&"[".repeat(depth));
        body.push_str("{\"leaf\":\"x\"}");
        body.push_str(&"]".repeat(depth));
        body.push('}');
        for ct in ["application/json", "text/plain"] {
            let raw = with_body("POST", "/app/1/api", ct, &body, &[]);
            let msg = HttpMessage::request(raw.into_bytes());
            let started = std::time::Instant::now();
            let found = discover_with(
                &msg,
                DiscoverOptions {
                    headers: true,
                    host: true,
                    structural: false,
                },
            );
            assert!(
                started.elapsed() < std::time::Duration::from_secs(5),
                "depth {depth} {ct}: discovery took {:?}",
                started.elapsed()
            );
            assert!(
                found.points.iter().any(|p| p.name == "top"),
                "depth {depth} {ct}: the shallow `top` value was not found: {:?}",
                found.points.iter().map(|p| &p.name).collect::<Vec<_>>()
            );
        }
    }
}

/// The two-500s traps only test something if the first 500 lands on a
/// probe, not on a calibration control (`hexeCAL…`): the
/// `TWO_500S_FIRST`-th changed-value request must be a probe.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_500s_land_on_a_probe() {
    for check in ["json-type-confusion", "boundary-input"] {
        let f = crate::assert::fixture(check, "adv_trap_two_500s_in_a_row");
        let run = crate::assert::run_or_panic(&f, Default::default()).await;
        let log = run.server.log.lock().unwrap().clone();
        let changed: Vec<String> = log
            .iter()
            .map(|r| String::from_utf8_lossy(&r.raw).into_owned())
            .filter(|r| r.as_bytes() != f.request.as_bytes())
            .collect();
        let at = changed
            .get(TWO_500S_FIRST - 1)
            .unwrap_or_else(|| panic!("{check}: only {} changed-value requests", changed.len()));
        assert!(
            !at.contains("hexeCAL"),
            "{check}: the first 500 lands on a calibration control, not a probe"
        );
    }
}

/// QA-2597: the evidence span of a marker split across a chunk boundary
/// starts at the marker's first raw byte and ends at its last, covering
/// only the chunk framing in between (not the whole body, not shifted).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chunked_split_span_is_exact() {
    let f = crate::assert::fixture("reflected-input", "adv_var_chunked_split");
    let run = crate::assert::run_or_panic(&f, Default::default()).await;
    let r = crate::assert::report_of(&f, &run);
    let issue = r.issue().expect("an issue");
    let span = issue
        .hit
        .spans
        .iter()
        .find(|s| s.which == hexe_core::findings::Side::Response)
        .expect("a response span");
    let rec = run
        .history
        .get(hexe_core::history::HistoryId(span.txn.0))
        .await
        .unwrap()
        .unwrap();
    let raw = rec.response.unwrap();
    let bytes = raw.as_bytes();
    let slice = &bytes[span.byte_range.start as usize..span.byte_range.end as usize];
    let text = String::from_utf8_lossy(slice);
    assert!(text.starts_with("hexeR3"), "span starts at {text:?}");
    let payload = String::from_utf8_lossy(&issue.payload.raw).into_owned();
    let tail = &payload[payload.len() - 4..];
    assert!(
        text.ends_with(tail),
        "span ends at {text:?}, payload {payload:?}"
    );
    // Drop the one `\r\n<hex size>\r\n` framing between the two pieces.
    let unframed = match text.split_once("\r\n") {
        Some((a, rest)) => match rest.split_once("\r\n") {
            Some((size, b)) if size.bytes().all(|c| c.is_ascii_hexdigit()) => format!("{a}{b}"),
            _ => text.to_string(),
        },
        None => text.to_string(),
    };
    assert_eq!(unframed, payload, "span {text:?}");
}

/// SC1 review nit: the `reflection-context` raise to medium matches only the
/// payload's own syntax class. In `adv_var_quote_stripped_in_bold` the `'`
/// class is reflected (low) and must stay low even though its marker is
/// followed by the `<` of `</b>`; the `<>` class is raised (its own `<`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reflection_context_raise_is_per_class() {
    let f = crate::assert::fixture("reflection-context", "adv_var_quote_stripped_in_bold");
    let run = crate::assert::run_or_panic(&f, Default::default()).await;
    let r = crate::assert::report_of(&f, &run);
    let by_payload = |p: &str| {
        r.issues()
            .find(|i| i.payload.raw == p.as_bytes())
            .unwrap_or_else(|| {
                panic!(
                    "no issue for {p:?}; issues: {:?}",
                    r.issues()
                        .map(|i| String::from_utf8_lossy(&i.payload.raw).into_owned())
                        .collect::<Vec<_>>()
                )
            })
    };
    assert_eq!(
        by_payload("hexeRfx7Ctx<>").severity,
        Severity::Medium,
        "the `<>` class lands raw in HTML: raised"
    );
    assert_eq!(
        by_payload("hexeRfx7Ctx'").severity,
        Severity::Low,
        "the `'` class was raised by the `<` of `</b>`, not its own character"
    );
}
