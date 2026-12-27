//! `deserialization-signal` (SR3, roadmap §5 M3): TP, safe twin, FP traps and
//! variants, plus the roadmap cases — matched, not matched, inconclusive
//! (a response cut at the client's size limit) and the budget cap (a patched
//! `max_requests` that leaves payloads unsent ends inconclusive, never
//! "clean").
//!
//! Payload rule (user decision 2026-12-22, coordinator answers 2026-12-23):
//! FORMAT MARKERS ONLY, never a gadget chain and never a real serialized
//! object. The in-box shapes are header fragments of public formats —
//! `rO0ABQ==` (Java stream magic, base64), `aced0005` (Java magic, hex),
//! `AAEAAAD/////` (.NET BinaryFormatter header), `O:8:"stdClass":` (PHP
//! serialized-object header), `gASV` (pickle protocol-4 header), `BAhv`
//! (Ruby Marshal header) — plus the plain-text twins `orange banana
//! notebook` and `silver window pencil` of similar length. Real serialized
//! objects stay user-supplied (`payloads = "@deser.txt"`).
//!
//! The fixture apps judge the MARKER SHAPE, not a marker word: the
//! vulnerable mock answers marker-shaped values with a deserializer error
//! page (public JDK `ObjectInputStream` message) and treats anything else
//! as opaque text (echoed verbatim, escaped); the safe twin escapes and
//! echoes everything verbatim. `trap_literal_echo` pins that the marker
//! text showing in an answer is reflection, not a hit; `trap_quoted_error`
//! pins `new_only` (a page showing the deserializer error text on every
//! request stays quiet); `trap_waf` pins mode "all" (a WAF block page
//! diverges from the controls — diff fires alone — but carries no error
//! text, so the signature misses and the run stays quiet).
//! Deviation from the record (documented in the Built note): detection
//! ships mode "all" (signature AND diff) where the record says "or" — a
//! lone diff would fire on any WAF block page; a no-reflection app and a
//! uniform refusal read quiet/not-matched (the engine's inconclusive
//! verdicts come from truncation, budget and generic refusal; there is no
//! per-host refusal grammar yet — same deferral as the LDAP, XPath and CRLF
//! records). Nothing leaves loopback.

use hexe_core::findings::Severity;

use crate::apps::{dynamic_page, random_500, GENERIC_500, RESULTS};
use crate::fixture::{
    app, get, grade, post_form, post_json, with_body, AppFactory, Band, Case, Evidence, Expect,
    Fixture,
};
use crate::req::Src;
use crate::server::{Body, Reply};

/// The deserialization check (SR3 family; siblings in `sr3.rs`,
/// `sr3_xpath.rs`, `sr3_crlf.rs`, `sr3_ssti.rs`).
const DESER: &str = "deserialization-signal";

const SEARCH: &str = "/app/1/search?q=hello";

/// The deserializer error text the mock raises for marker-shaped values —
/// the public JDK `ObjectInputStream` message, sourced independently of any
/// payload repository.
const DESER_ERR: &str = "invalid stream header";

/// Another family's error text (the cross-family trap): SQL, not
/// deserialization.
const OTHER_ERR: &str = "SQLSTATE[42000]: Syntax error or access violation";

/// The marker fragments the mock judges (one per in-box format marker).
const MARKERS: [&str; 6] = ["rO0AB", "aced0005", "AAEAAAD", "O:8:", "gASV", "BAhv"];

/// Does the value carry a format-marker shape?
fn is_marker(v: &str) -> bool {
    MARKERS.iter().any(|m| v.contains(m))
}

/// HTML-escape a value for the verbatim-echo paths.
fn escape(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The vulnerable mock: judges the marker shape — marker-shaped values draw
/// a deserializer error page, anything else is treated as opaque text and
/// echoed verbatim (escaped).
fn deserializing(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        if is_marker(&v) {
            Reply::new(
                500,
                format!("<html><body><h1>Error</h1><pre>{DESER_ERR}</pre></body></html>"),
            )
        } else {
            Reply::ok(format!(
                "<html><body><h2>Results</h2><p>{}</p></body></html>",
                escape(&v)
            ))
        }
    })
}

/// The safe twin: escapes and echoes the value verbatim — the marker text
/// in the answer is reflection, not a hit.
fn echoing(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        Reply::ok(format!(
            "<html><body><h2>Results</h2><p>{}</p></body></html>",
            escape(&v)
        ))
    })
}

/// Another family's error text on a marker-shaped value: the deserialization
/// signature must not fire on it (no deserializer error text).
fn family_erroring(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        if is_marker(&v) {
            Reply::new(
                500,
                format!("<html><body><h1>Error</h1><pre>{OTHER_ERR}</pre></body></html>"),
            )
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

/// Every `deserialization-signal` fixture.
pub fn all() -> Vec<Fixture> {
    let q = || Src::Query("q");
    vec![
        // TP: the in-box format markers alone — the marker shapes draw
        // deserializer error text (new versus baseline) and diverge from the
        // controls; the plain-text twins answer like the controls.
        Fixture::new(
            DESER,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            deserializing(q()),
        )
        .evidence(Evidence::Span(DESER_ERR)),
        // The safe twin: escapes and echoes verbatim.
        Fixture::new(
            DESER,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            echoing(q()),
        ),
        Fixture::new(
            DESER,
            "trap_generic_error",
            Case::Trap("generic-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::new(500, GENERIC_500)),
        ),
        // The negative: a page showing the deserializer error text on EVERY
        // request (baseline included) gives no finding — `new_only` subtracts
        // what the baseline already shows.
        Fixture::new(
            DESER,
            "trap_quoted_error",
            Case::Trap("quoted-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            {
                let err = DESER_ERR;
                app(move |_req, _ctx| {
                    Reply::ok(format!(
                        "<h2>Troubleshooting</h2><p>If you see this error: {err} — contact support</p>"
                    ))
                })
            },
        ),
        // The marker text in the answer is reflection, not a hit — a raw
        // verbatim echo of the shape stays quiet (the signature looks for
        // error text, never the marker).
        Fixture::new(
            DESER,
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
        // reads quiet under the shipped members — the engine's inconclusive
        // verdicts come from truncation, budget and generic refusal.
        Fixture::new(
            DESER,
            "trap_no_reflection",
            Case::Trap("no-reflection"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::ok(RESULTS)),
        ),
        // Record deviation (same deferral as the LDAP/XPath/CRLF records): a
        // uniform refusal reads quiet — the engine has no per-host refusal
        // grammar yet, so the record's "inconclusive" is not reachable.
        Fixture::new(
            DESER,
            "trap_uniform_refusal",
            Case::Trap("uniform-refusal"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::new(403, "<html><body><h1>Forbidden</h1></body></html>")),
        ),
        Fixture::new(
            DESER,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            random_500(app(|_req, _ctx| Reply::ok(RESULTS))),
        ),
        // A WAF that blocks the marker shapes (serialized-object headers are
        // a classic WAF signature): the block page diverges from the controls
        // (the diff member fires alone) but carries no deserializer error
        // text, so the signature misses and mode "all" keeps the run quiet.
        Fixture::new(
            DESER,
            "trap_waf",
            Case::Trap("waf-block"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(move |req, _ctx| {
                let v = req.query("q").unwrap_or_default(); // decoded
                if is_marker(&v) {
                    Reply::new(403, "<html><body><h1>Blocked</h1></body></html>")
                } else {
                    Reply::ok(format!(
                        "<html><body><h2>Results</h2><p>{}</p></body></html>",
                        escape(&v)
                    ))
                }
            }),
        ),
        // Another family's error text on a marker-shaped value.
        Fixture::new(
            DESER,
            "trap_other_family",
            Case::Trap("other-family"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            family_erroring(q()),
        ),
        // A fresh dynamic page (tokens, timestamps) on every request.
        Fixture::new(
            DESER,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, ctx| Reply::ok(dynamic_page(ctx, ""))),
        ),
        Fixture::new(
            DESER,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json("/app/1/search", r#"{"filter":{"meta":{"q":"hello"}}}"#, &[]),
            "q",
            deserializing(Src::Json("q")),
        ),
        Fixture::new(
            DESER,
            "var_form",
            Case::Variant("form"),
            Expect::Fire(None),
            post_form("/app/1/search", "q=hello", &[]),
            "q",
            deserializing(Src::Form("q")),
        ),
        Fixture::new(
            DESER,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            get(SEARCH, &["Cookie: pref=hello"]),
            "pref",
            deserializing(Src::Cookie("pref")),
        ),
        // Header points insert verbatim (`Encoding::None`), so the marker
        // shape arrives raw — no line breaks are involved, so this point is
        // safe to keep (unlike CRLF) and the mock judges the shape directly.
        Fixture::new(
            DESER,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get(SEARCH, &["X-Hexe-Note: hello"]),
            "X-Hexe-Note",
            deserializing(Src::Header("X-Hexe-Note")),
        ),
        // The probe travels percent-encoded in the query; the app reads the
        // decoded value (`Req::query` decodes).
        Fixture::new(
            DESER,
            "var_encoded",
            Case::Variant("encoded"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            deserializing(q()),
        ),
        Fixture::new(
            DESER,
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
            deserializing(Src::Json("q")),
        ),
        // A response cut at the client's size limit is not judged.
        Fixture::new(
            DESER,
            "inconclusive_truncated",
            Case::Twin,
            Expect::InconclusiveBecause("size limit"),
            get(SEARCH, &[]),
            "q",
            app(move |req, _ctx| {
                let v = req.query("q").unwrap_or_default(); // decoded
                if is_marker(&v) {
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
            DESER,
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::ok(RESULTS)),
        )
        .patch("max_requests = 20", "max_requests = 4"),
        Fixture::na(
            DESER,
            "var_second_order",
            Case::Variant("second-order"),
            "the check does not claim second-order deserialization",
        ),
    ]
}

crate::fixture_tests!(
    "deserialization-signal";
    tp, twin, trap_generic_error, trap_quoted_error, trap_literal_echo, trap_no_reflection,
    trap_uniform_refusal, trap_random_500, trap_waf, trap_other_family, trap_dynamic,
    var_nested_json, var_form, var_cookie, var_header, var_encoded, var_content_type,
    inconclusive_truncated, budget_cut
);
crate::standard_tests!("deserialization-signal");
