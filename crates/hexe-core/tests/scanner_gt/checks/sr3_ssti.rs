//! `ssti-expression-eval` (SR3, roadmap §5 M3) — the EVALUATED-PRODUCT leg
//! after the 2026-12-23 split (coordinator Review 2): the check schema
//! applies detect mode check-wide and cannot nest per-member logic, so the
//! smallest way to let the product alone suffice while error texts still
//! need the diff is two checks — this one (product, signature alone) and
//! `ssti-error-signal` (error text, mode "all", fixtures in
//! `sr3_ssti_error.rs`).
//!
//! Payload rule (coordinator, 2026-12-23): in-box shapes are tag-wrapped
//! products of two four-digit numbers inside common delimiters —
//! `{{1234*5678}}`, `${1234*5678}` — nothing else inside the delimiters.
//! The product 7006652 was chosen so it does not appear in a page by
//! accident; the literal expression showing in an answer is reflection, not
//! a hit. Engine syntax beyond the common delimiters stays user-supplied
//! (`payloads = "@ssti.txt"`).
//!
//! The fixture apps judge the ARITHMETIC SHAPE, not a marker word: the
//! vulnerable mock evaluates product shapes (`*`) to the product page and
//! echoes anything else verbatim (escaped); the safe twin escapes and echoes
//! everything verbatim. `trap_literal_echo` pins the coordinator's rule
//! (2026-12-23) that the literal expression in the answer is reflection, not
//! a hit; `trap_calculator_baseline` pins Review 2 item 4a (a calculator-like
//! page whose BASELINE value was already a calculation shows the product in
//! the baseline, so `new_only` stays quiet).
//!
//! Review 2 item 2 (big pages): `var_big_page` renders the evaluated product
//! inside ~60 KB of stable page whose non-product content varies per value
//! (baseline/controls/product get distinct stable sections, like a real page
//! whose content varies per request). Verified against the engine's matcher
//! math (matcher/builtins/diff.rs + matcher/calibrate.rs): the product adds
//! ~14 bytes and ~13 trigrams — inside the calibration length margin
//! (range + 3σ) and far above the control similarity floor — so a diff
//! member cannot see it while the new_only signature can. The fixture is
//! RED FIRST against the pre-split mode-all configuration (signature fires,
//! diff does not, mode all misses) and green under this signature-only leg.
//!
//! Review 2 item 3 (number formats): `var_fmt_comma` / `var_fmt_dot` /
//! `var_fmt_nbsp` render the product with digit-group separators (FreeMarker
//! prints `7,006,652`); the signature patterns accept the plain, comma, dot,
//! space and no-break-space formats (space shares the comma mechanism, no
//! separate fixture). RED FIRST against the pre-split patterns (plain product
//! only).
//!
//! Deviation from the pre-split record: a no-reflection app reads
//! quiet/not-matched under the shipped member (the engine's inconclusive
//! verdicts come from truncation, budget and generic refusal, not from
//! absence of reflection) — `trap_no_reflection` pins the quiet outcome.
//! Nothing leaves loopback.

use hexe_core::findings::Severity;

use crate::apps::{dynamic_page, random_500, waf, GENERIC_500, RESULTS};
use crate::fixture::{
    app, get, grade, post_form, post_json, with_body, AppFactory, Band, Case, Evidence, Expect,
    Fixture,
};
use crate::req::Src;
use crate::server::{Body, Reply};

/// The SSTI product-leg check (SR3 family; siblings in `sr3.rs`,
/// `sr3_xpath.rs`, `sr3_crlf.rs`, `sr3_deser.rs`, `sr3_ssti_error.rs`).
const SSTI: &str = "ssti-expression-eval";

const SEARCH: &str = "/app/1/search?q=hello";

/// The evaluated product of the in-box canary shapes (1234*5678) — the
/// signature patterns look for this number in five digit-group formats,
/// never the literal expression.
const PRODUCT: &str = "7006652";

/// Another family's error text (the cross-family trap): LDAP, not SSTI.
const LDAP_ERR: &str = "javax.naming.directory.InvalidSearchFilterException: unbalanced \
     parenthesis in search filter near 'hexeLDAP)'";

/// HTML-escape a value for the verbatim-echo paths.
fn escape(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The vulnerable mock: judges the arithmetic shape — product shapes (`*`)
/// render the evaluated product page, division shapes (`/`) raise an
/// engine-style error page (only the pre-split combined check ever sent
/// those; kept so the red-first run at the parent commit behaves like the
/// old check), anything else is echoed verbatim (escaped).
fn evaluating(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        if v.contains('/') {
            Reply::new(
                500,
                "<html><body><h1>Error</h1><pre>division by zero</pre></body></html>".to_string(),
            )
        } else if v.contains('*') {
            Reply::ok(format!(
                "<html><body><h2>Results</h2><p>{PRODUCT}</p></body></html>"
            ))
        } else {
            Reply::ok(format!(
                "<html><body><h2>Results</h2><p>{}</p></body></html>",
                escape(&v)
            ))
        }
    })
}

/// The safe twin: escapes and echoes the value verbatim — the literal
/// expression in the answer is reflection, not a hit (coordinator,
/// 2026-12-23).
fn echoing(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        Reply::ok(format!(
            "<html><body><h2>Results</h2><p>{}</p></body></html>",
            escape(&v)
        ))
    })
}

/// Another family's error text on an arithmetic-shaped value: the product
/// signature must not fire on it (no product number).
fn family_erroring(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        if v.contains('*') || v.contains('/') {
            Reply::new(
                500,
                format!("<html><body><h1>Error</h1><pre>{LDAP_ERR}</pre></body></html>"),
            )
        } else {
            Reply::ok(RESULTS)
        }
    })
}

/// A calculator-like page: any multiplication shape is evaluated for real,
/// the BASELINE value included (Review 2 item 4a). The baseline request
/// carries `q=1234*5678`, so the canary product already shows in the
/// baseline response and `new_only` correctly stays quiet.
fn calculating(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        let expr: String = v
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == '*')
            .collect();
        if let Some((a, b)) = expr.split_once('*') {
            if let (Ok(a), Ok(b)) = (a.parse::<u64>(), b.parse::<u64>()) {
                return Reply::ok(format!(
                    "<html><body><h2>Result</h2><p>{}</p></body></html>",
                    a * b
                ));
            }
        }
        Reply::ok(format!(
            "<html><body><h2>Results</h2><p>{}</p></body></html>",
            escape(&v)
        ))
    })
}

/// ~60 KB of stable filler for the big-page fixture (Review 2 item 2).
const BIG_PARAGRAPH: &str = "<p>Lorem ipsum dolor sit amet, consectetur adipiscing elit, \
     sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim \
     veniam, quis nostrud exercitation ullamco laboris.</p>\n";

/// The stable section the baseline and the product probes get.
const SECTION_BASE: &str = "<p>The quick brown fox jumps over the lazy dog.</p>";

/// The stable section the 17-char canary controls get — different vocabulary,
/// so the calibration control distribution has real spread (the engine's
/// similarity floor is the lowest pairwise trigram similarity among
/// baseline+controls; matcher/calibrate.rs).
const SECTION_ALT: &str =
    "<p>Pack my box with five dozen liquor jugs; sphinx of black quartz, judge my vow.</p>";

/// The big-page mock (Review 2 item 2): ~60 KB of stable page whose
/// non-product content varies per value — the baseline and product probes
/// share SECTION_BASE, the canary controls get SECTION_ALT. The evaluated
/// product adds ~14 bytes and ~13 trigrams: inside the calibration length
/// margin and far above the similarity floor, so a diff member cannot see
/// it (verified against matcher/builtins/diff.rs + matcher/calibrate.rs);
/// the new_only signature can. Division shapes (only sent by the pre-split
/// combined check) get the baseline section with no product and no error
/// text.
fn bigpaging(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        let mut body = String::new();
        while body.len() < 60 * 1024 {
            body.push_str(BIG_PARAGRAPH);
        }
        if v.contains('*') {
            body.push_str(SECTION_BASE);
            body.push_str(&format!("<p>{PRODUCT}</p>"));
        } else if v.len() == 17 {
            // The calibration canaries (`hexeCAL{mix:08x}{i:02x}`) are always
            // 17 chars; give them a distinct section so the control
            // distribution has real spread.
            body.push_str(SECTION_ALT);
        } else {
            body.push_str(SECTION_BASE);
        }
        Reply::ok(body)
    })
}

/// A mock that renders the evaluated product with digit-group separators
/// (Review 2 item 3): product shapes get `7{sep}006{sep}652`, anything else
/// is echoed verbatim (escaped).
fn formatted(src: Src, sep: &str) -> AppFactory {
    let sep = sep.to_string();
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        if v.contains('*') {
            let grouped = format!("7{0}006{0}652", sep);
            Reply::ok(format!(
                "<html><body><h2>Results</h2><p>{grouped}</p></body></html>"
            ))
        } else {
            Reply::ok(format!(
                "<html><body><h2>Results</h2><p>{}</p></body></html>",
                escape(&v)
            ))
        }
    })
}

/// The client's body cap in the truncation fixture.
const TRUNC_CAP: usize = 4096;

/// A 200 whose body streams far past [`TRUNC_CAP`] (the client cuts it).
fn huge() -> Reply {
    let mut r = Reply::ok("");
    r.body = Body::Huge(256 * 1024);
    r
}

/// Every `ssti-expression-eval` fixture (product leg).
pub fn all() -> Vec<Fixture> {
    let q = || Src::Query("q");
    vec![
        // TP: the in-box canary shapes alone — the product shapes render the
        // evaluated product (new versus baseline); the signature alone
        // suffices (no diff member on this leg).
        Fixture::new(
            SSTI,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            evaluating(q()),
        )
        .evidence(Evidence::Span(PRODUCT)),
        // The safe twin: escapes and echoes verbatim.
        Fixture::new(
            SSTI,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            echoing(q()),
        ),
        Fixture::new(
            SSTI,
            "trap_generic_error",
            Case::Trap("generic-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::new(500, GENERIC_500)),
        ),
        // The literal expression in the answer is reflection, not a hit — a
        // raw verbatim echo of the shape stays quiet (the patterns only
        // match the evaluated product, never the literal expression).
        Fixture::new(
            SSTI,
            "trap_literal_echo",
            Case::Trap("literal-echo"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(move |req, _ctx| {
                let v = req.query("q").unwrap_or_default(); // decoded
                Reply::ok(format!("<html><body><p>{v}</p></body></html>"))
            }),
        ),
        // Record deviation (documented in the Built note): a no-reflection app
        // reads quiet under the shipped member — the engine's inconclusive
        // verdicts come from truncation, budget and generic refusal.
        Fixture::new(
            SSTI,
            "trap_no_reflection",
            Case::Trap("no-reflection"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::ok(RESULTS)),
        ),
        // Review 2 item 4a: a calculator-like page whose BASELINE value was
        // already a calculation — the product already shows in the baseline,
        // so `new_only` subtracts it and the run stays quiet.
        Fixture::new(
            SSTI,
            "trap_calculator_baseline",
            Case::Trap("calculator-baseline"),
            Expect::Quiet,
            get("/app/1/calc?q=1234*5678", &[]),
            "q",
            calculating(q()),
        ),
        Fixture::new(
            SSTI,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            random_500(app(|_req, _ctx| Reply::ok(RESULTS))),
        ),
        // A WAF that blocks the shapes (they carry delimiters and operators,
        // not ASCII alphanumerics): the block page carries no product, so the
        // signature misses and the run stays quiet.
        Fixture::new(
            SSTI,
            "trap_waf",
            Case::Trap("waf-block"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            waf(evaluating(q()), q()),
        ),
        // Another family's error text on an arithmetic-shaped value.
        Fixture::new(
            SSTI,
            "trap_other_family",
            Case::Trap("other-family"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            family_erroring(q()),
        ),
        // A fresh dynamic page (tokens, timestamps) on every request.
        Fixture::new(
            SSTI,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, ctx| Reply::ok(dynamic_page(ctx, ""))),
        ),
        // Review 2 item 2: the evaluated product inside ~60 KB of stable
        // page with per-value content variance. RED FIRST against the
        // pre-split mode-all configuration (the diff member cannot see the
        // product; mode all misses); green under this signature-only leg.
        // The client cap is pinned above the page size so nothing truncates.
        Fixture::new(
            SSTI,
            "var_big_page",
            Case::Variant("big-page"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            bigpaging(q()),
        )
        .client_cap(128 * 1024),
        // Review 2 item 3: the product printed with digit-group separators.
        // RED FIRST against the pre-split patterns (plain product only).
        Fixture::new(
            SSTI,
            "var_fmt_comma",
            Case::Variant("fmt-comma"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            formatted(q(), ","),
        ),
        Fixture::new(
            SSTI,
            "var_fmt_dot",
            Case::Variant("fmt-dot"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            formatted(q(), "."),
        ),
        Fixture::new(
            SSTI,
            "var_fmt_nbsp",
            Case::Variant("fmt-nbsp"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            formatted(q(), "\u{00A0}"),
        ),
        Fixture::new(
            SSTI,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json("/app/1/search", r#"{"filter":{"meta":{"q":"hello"}}}"#, &[]),
            "q",
            evaluating(Src::Json("q")),
        ),
        Fixture::new(
            SSTI,
            "var_form",
            Case::Variant("form"),
            Expect::Fire(None),
            post_form("/app/1/search", "q=hello", &[]),
            "q",
            evaluating(Src::Form("q")),
        ),
        Fixture::new(
            SSTI,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            get(SEARCH, &["Cookie: pref=hello"]),
            "pref",
            evaluating(Src::Cookie("pref")),
        ),
        // Header points insert verbatim (`Encoding::None`), so the arithmetic
        // shape arrives raw — no line breaks are involved, so this point is
        // safe to keep (unlike CRLF) and the mock judges the shape directly.
        Fixture::new(
            SSTI,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get(SEARCH, &["X-Hexe-Note: hello"]),
            "X-Hexe-Note",
            evaluating(Src::Header("X-Hexe-Note")),
        ),
        // The probe travels percent-encoded in the query; the app reads the
        // decoded value (`Req::query` decodes).
        Fixture::new(
            SSTI,
            "var_encoded",
            Case::Variant("encoded"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            evaluating(q()),
        ),
        Fixture::new(
            SSTI,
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
            evaluating(Src::Json("q")),
        ),
        // A response cut at the client's size limit is not judged.
        Fixture::new(
            SSTI,
            "inconclusive_truncated",
            Case::Twin,
            Expect::InconclusiveBecause("size limit"),
            get(SEARCH, &[]),
            "q",
            app(move |req, _ctx| {
                let v = req.query("q").unwrap_or_default(); // decoded
                if v.contains('*') || v.contains('/') {
                    huge()
                } else {
                    Reply::ok(RESULTS)
                }
            }),
        )
        .client_cap(TRUNC_CAP),
        // Budget cap: the baseline and the two controls fit, the second
        // payload does not — the run ends inconclusive, never "clean".
        Fixture::new(
            SSTI,
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::ok(RESULTS)),
        )
        .patch("max_requests = 20", "max_requests = 4"),
        Fixture::na(
            SSTI,
            "var_second_order",
            Case::Variant("second-order"),
            "the check does not claim second-order evaluation",
        ),
    ]
}

crate::fixture_tests!(
    "ssti-expression-eval";
    tp, twin, trap_generic_error, trap_literal_echo, trap_no_reflection,
    trap_calculator_baseline, trap_random_500, trap_waf, trap_other_family, trap_dynamic,
    var_big_page, var_fmt_comma, var_fmt_dot, var_fmt_nbsp, var_nested_json, var_form,
    var_cookie, var_header, var_encoded, var_content_type, inconclusive_truncated, budget_cut
);
crate::standard_tests!("ssti-expression-eval");
