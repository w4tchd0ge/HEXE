//! The SR3 injection-signal family (roadmap §5 M3). Each check ships a TP, a
//! safe twin, FP traps and FN variants, plus the four roadmap cases — matched,
//! not matched, inconclusive (a response cut at the client's size limit) and
//! the budget cap (a patched `max_requests` that leaves payloads unsent ends
//! inconclusive, never "clean").
//!
//! - `ldap-injection-signal`: the in-box probes are minimal non-destructive
//!   syntax breakers — `hexeLDAP(` and `hexeLDAP)`, one unbalanced parenthesis
//!   each, no wildcards, nothing that widens or changes a query. The fixture
//!   apps judge FILTER SYNTAX, not a marker word: the vulnerable mock builds
//!   `(uid=<value>)` by raw interpolation and errors when that filter is
//!   unbalanced; the safe twin escapes the value per RFC 4515 (\28, \29, …)
//!   first, so its filter stays balanced and no finding ever fires.
//! - `command-injection-signal` (active) and `command-injection-intrusive`: the
//!   SR3 rework (payload policy 2026-12-26) ships WORKING, non-destructive
//!   detection probes — `sleep` behind a shell separator (time),
//!   `curl`/`wget`/`dig`/`nslookup` of the operator's own Oracle host
//!   (callback), and shell error text as a capped lead (signature). The
//!   vulnerable mocks judge what a real shell would do: WAIT for a
//!   `sleep`/`ping`/`timeout` (`cmd_sleepy`), or LOOK UP / FETCH the planted
//!   Oracle host (`cmd_fetcher`, via `oast_react`). The safe twin runs the value
//!   as an argv element (no shell) — no wait, no lookup, no error. Because the
//!   checks require an Oracle (`uses_oast`), a clean target is INCONCLUSIVE
//!   ("a miss is never safe"), never NotMatched — the callback leg's rail,
//!   shared with `blind-injection-oast`; the FP traps therefore use
//!   `Expect::NoIssue` (they must never report, verdict aside).
//!
//! The shared negative is `trap_quoted_error`: an app showing the error text on
//! every request gives no finding (`new_only` subtracts what the baseline
//! already shows). Nothing leaves loopback.

use hexe_core::findings::Severity;
use hexe_core::oast::InteractionKind;

use crate::apps::{dynamic_page, jitter_real, random_500, waf, GENERIC_500, RESULTS};
use crate::fixture::{
    app, get, grade, post_form, post_json, with_body, AppFactory, Band, Case, Evidence, Expect,
    Fixture,
};
use crate::req::Src;
use crate::server::{Body, OastMode, Reply};

/// The SR3 checks built so far (roadmap §5 M3 order; the rest of the family
/// follows in their own items). `xpath-injection-signal` fixtures live in
/// `sr3_xpath.rs`, `crlf-response-splitting` in `sr3_crlf.rs`,
/// `ssti-expression-eval` in `sr3_ssti.rs`, `ssti-error-signal` in
/// `sr3_ssti_error.rs`, `deserialization-signal` in `sr3_deser.rs`.
pub const SR3_CHECKS: &[&str] = &[
    "ldap-injection-signal",
    "command-injection-signal",
    "command-injection-intrusive",
    "xpath-injection-signal",
    "crlf-response-splitting",
    "ssti-expression-eval",
    "ssti-error-signal",
    "deserialization-signal",
];

const LDAP: &str = "ldap-injection-signal";

const SEARCH: &str = "/app/1/search?q=hello";

/// The LDAP parser error text the vulnerable mock leaks (the Java JNDI
/// shape WSTG-INPV-06 names).
const LDAP_ERR: &str = "javax.naming.directory.InvalidSearchFilterException: unbalanced \
     parenthesis in search filter near 'hexeLDAP)'";

/// A generic LDAP-ish error text only the check's low-weight generic pattern
/// matches (lowered to tentative, like the SQL family's generic pattern).
const LDAP_GENERIC_ERR: &str = "LDAP query failed: filter error near the given value";

/// Another family's error text (the cross-family trap): SQL, not LDAP.
const SQL_ERR: &str = "You have an error in your SQL syntax; check the manual that corresponds \
     to your MySQL server version for the right syntax to use near 'x' at line 1";

/// The filter a vulnerable app builds from the value: raw interpolation, so
/// a parenthesis in the value unbalances the filter and the parser errors.
fn filter_of(value: &str) -> String {
    format!("(uid={value})")
}

/// True when the filter built from `value` is unbalanced — the vulnerable
/// signal: the mock fails on filter syntax, not on a marker word.
fn unbalanced(value: &str) -> bool {
    let f = filter_of(value);
    f.matches('(').count() != f.matches(')').count()
}

/// RFC 4515 filter-value escaping (the safe app): backslash first, then the
/// metacharacters, so the built filter stays balanced whatever the value.
fn rfc4515_escape(value: &str) -> String {
    value
        .replace('\\', "\\5c")
        .replace('(', "\\28")
        .replace(')', "\\29")
        .replace('*', "\\2a")
        .replace('\0', "\\00")
}

/// A 500 with `error` when the filter built from the value is unbalanced,
/// else the results page.
fn erroring(src: Src, error: &'static str) -> AppFactory {
    app(move |req, _ctx| {
        let v = src.get(req).unwrap_or_default();
        if unbalanced(&v) {
            Reply::new(
                500,
                format!("<html><body><h1>Error</h1><pre>{error}</pre></body></html>"),
            )
        } else {
            Reply::ok(RESULTS)
        }
    })
}

/// The safe twin: the same filter builder, but the value is escaped per
/// RFC 4515 first, so the filter stays balanced and no error ever surfaces.
fn escaping(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let v = rfc4515_escape(&src.get(req).unwrap_or_default());
        let _filter = filter_of(&v); // built from the escaped value: balanced, no error
        Reply::ok(RESULTS)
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

/// Every `ldap-injection-signal` fixture.
fn ldap_injection_signal() -> Vec<Fixture> {
    let q = || Src::Query("q");
    vec![
        Fixture::new(
            LDAP,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            erroring(q(), LDAP_ERR),
        )
        .evidence(Evidence::Span("InvalidSearchFilterException")),
        // The same route and filter builder, the value escaped per RFC 4515.
        Fixture::new(
            LDAP,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            escaping(q()),
        ),
        // The same 500 page, without the error text.
        Fixture::new(
            LDAP,
            "trap_generic_error",
            Case::Trap("generic-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::new(500, GENERIC_500)),
        ),
        // The negative: an app showing the LDAP error text on EVERY request
        // (baseline included) gives no finding — `new_only` subtracts what
        // the baseline already shows.
        Fixture::new(
            LDAP,
            "trap_quoted_error",
            Case::Trap("quoted-error"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            {
                let err = LDAP_ERR;
                app(move |_req, _ctx| {
                    Reply::ok(format!(
                        "<h2>Troubleshooting</h2><p>If you see this message, contact support:</p><pre>{err}</pre>"
                    ))
                })
            },
        ),
        Fixture::new(
            LDAP,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            random_500(app(|_req, _ctx| Reply::ok(RESULTS))),
        ),
        // A WAF that blocks the probe shapes (they carry a parenthesis, which
        // is not ASCII alphanumeric): the block page carries no LDAP error
        // text, so the signature member misses and the run stays quiet (the
        // diff member alone never matches: mode = "all").
        Fixture::new(
            LDAP,
            "trap_waf",
            Case::Trap("waf-block"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            waf(erroring(q(), LDAP_ERR), q()),
        ),
        // Another family's error text on an unbalanced filter: the LDAP
        // patterns must not fire on it.
        Fixture::new(
            LDAP,
            "trap_other_family",
            Case::Trap("other-family"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            erroring(q(), SQL_ERR),
        ),
        // A fresh dynamic page (tokens, timestamps) on every request.
        Fixture::new(
            LDAP,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "q",
            app(|_req, ctx| Reply::ok(dynamic_page(ctx, ""))),
        ),
        Fixture::new(
            LDAP,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json("/app/1/search", r#"{"filter":{"meta":{"q":"hello"}}}"#, &[]),
            "q",
            erroring(Src::Json("q"), LDAP_ERR),
        ),
        Fixture::new(
            LDAP,
            "var_form",
            Case::Variant("form"),
            Expect::Fire(None),
            post_form("/app/1/search", "q=hello", &[]),
            "q",
            erroring(Src::Form("q"), LDAP_ERR),
        ),
        Fixture::new(
            LDAP,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            get(SEARCH, &["Cookie: pref=hello"]),
            "pref",
            erroring(Src::Cookie("pref"), LDAP_ERR),
        ),
        Fixture::new(
            LDAP,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get(SEARCH, &["X-Hexe-Note: hello"]),
            "X-Hexe-Note",
            erroring(Src::Header("X-Hexe-Note"), LDAP_ERR),
        ),
        // The probe travels percent-encoded in the query; the app reads the
        // decoded value (`Req::query` decodes) and the filter it builds from
        // it is unbalanced.
        Fixture::new(
            LDAP,
            "var_encoded",
            Case::Variant("encoded"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "q",
            erroring(q(), LDAP_ERR),
        ),
        Fixture::new(
            LDAP,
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
            erroring(Src::Json("q"), LDAP_ERR),
        ),
        // Only the generic pattern matches: the issue is lowered to
        // tentative, like the SQL family's generic-only variant.
        Fixture::new(
            LDAP,
            "var_generic_pattern_lowered",
            Case::Variant("generic-only"),
            Expect::Fire(Some(grade(Severity::High, Band::Tentative))),
            get(SEARCH, &[]),
            "q",
            erroring(q(), LDAP_GENERIC_ERR),
        ),
        // A response cut at the client's size limit is not judged.
        Fixture::new(
            LDAP,
            "inconclusive_truncated",
            Case::Twin,
            Expect::InconclusiveBecause("size limit"),
            get(SEARCH, &[]),
            "q",
            app(move |req, _ctx| {
                let v = req.query("q").unwrap_or_default(); // decoded
                if unbalanced(&v) {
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
            LDAP,
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| Reply::ok(RESULTS)),
        )
        .patch("max_requests = 20", "max_requests = 4"),
        Fixture::na(
            LDAP,
            "var_second_order",
            Case::Variant("second-order"),
            "the check does not claim second-order errors",
        ),
    ]
}

// --- command-injection family (SR3 rework: time + OAST + error-lead) ------------

const CMDI: &str = "command-injection-signal";
const CMDI_INTRUSIVE: &str = "command-injection-intrusive";

/// The time scale these fixtures run at (5000 ms threshold → 500 ms), as
/// `timing.rs`.
const CMDI_SCALE: f64 = crate::checks::timing::SCALE;

/// Three times the shipped 5000 ms threshold (unscaled), as `timing.rs`: a
/// delay comfortably past it once scaled.
const CMDI_DELAY_MS: f64 = 15_000.0;

/// The dns + http channels the out-of-band leg judges.
const BOTH_OAST: &[InteractionKind] = &[InteractionKind::Dns, InteractionKind::Http];

/// The shell parser error text a vulnerable mock leaks when it fails to build a
/// command from the value (a realistic dash message).
const SHELL_ERR: &str = "/bin/sh: 1: Syntax error: \"(\" unexpected";

/// Another family's error text (the cross-family trap): SQL, not shell — the
/// shell signature patterns must not fire on it.
const SHELL_OTHER_ERR: &str =
    "You have an error in your SQL syntax; check the manual near 'x' at line 1";

/// The seconds a `sleep N` / `timeout N` / `ping -c N` / `ping -n N` wait shape
/// in `v` asks for, if any — what a vulnerable shell would wait. `${IFS}` reads
/// as a space. `None` when the value carries no wait command.
fn wait_secs(v: &str) -> Option<u32> {
    let v = v.replace("${IFS}", " ");
    for kw in ["sleep", "timeout", "-c", "-n"] {
        if let Some(i) = v.find(kw) {
            let after = &v[i + kw.len()..];
            let digits: String = after
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(char::is_ascii_digit)
                .collect();
            if let Ok(n) = digits.parse::<u32>() {
                return Some(n);
            }
        }
    }
    None
}

/// True when `v` carries a shell separator / substitution a naive
/// `echo <value>` builder would choke on (used by the error-lead mock; the
/// baseline `hello` carries none).
fn has_shell_metachar(v: &str) -> bool {
    ['|', ';', '&', '`', '\n'].iter().any(|c| v.contains(*c)) || v.contains("$(")
}

/// The plain timing TP: delays every request whose value carries a wait command
/// by a FIXED amount (a shell that slept). A fixed delay does not scale with the
/// x2 shape, so the issue stays firm.
fn cmd_sleepy(src: Src) -> AppFactory {
    app(move |req, ctx| {
        let r = Reply::ok(RESULTS);
        if wait_secs(&src.get(req).unwrap_or_default()).is_some() {
            r.delayed(ctx.ms(CMDI_DELAY_MS))
        } else {
            r
        }
    })
}

/// The safe twin: the value is run as a single argv element (no shell), so the
/// metacharacters are literal data — no wait, no lookup, no error, whatever the
/// value.
fn cmd_argv(src: Src) -> AppFactory {
    app(move |req, _ctx| {
        let _argv = ["echo", &src.get(req).unwrap_or_default()]; // one literal arg, no shell
        Reply::ok(RESULTS)
    })
}

/// The out-of-band TP: the vulnerable shell runs the `curl`/`dig`/… shape, so
/// the target looks up / fetches the planted Oracle host. `oast_react` makes the
/// mock Oracle record the interaction for the minted label; a value without a
/// label (a `sleep` shape) is a no-op.
fn cmd_fetcher() -> AppFactory {
    app(|req, ctx| {
        ctx.oast_react(req);
        Reply::ok(RESULTS)
    })
}

/// An FP trap for the callback leg: the value (with the planted host) is echoed
/// into the body but nothing fetches or resolves it — reflection is not a
/// callback, so the run reports nothing (inconclusive: a miss is never "safe").
fn cmd_reflect_host(src: Src) -> AppFactory {
    app(move |req, _ctx| Reply::ok(format!("<p>host: {}</p>", src.get(req).unwrap_or_default())))
}

/// The error-text lead: returns NEW shell parser error text when the value
/// carries a shell metacharacter (the baseline `hello` carries none), else the
/// results page. The capped `new_only` signature grades it tentative.
fn cmd_error_lead(src: Src, error: &'static str) -> AppFactory {
    app(move |req, _ctx| {
        if has_shell_metachar(&src.get(req).unwrap_or_default()) {
            Reply::ok(format!("<html><body><pre>{error}</pre></body></html>"))
        } else {
            Reply::ok(RESULTS)
        }
    })
}

/// The detection fixtures shared by the active and intrusive command-injection
/// checks (both ship the same time + OAST + error-lead legs). The check
/// requires an Oracle (`uses_oast`), so every fixture attaches one; a clean
/// target is therefore INCONCLUSIVE ("a miss is never safe"), never NotMatched.
fn cmdi_common(check: &'static str) -> Vec<Fixture> {
    let q = || Src::Query("q");
    vec![
        // Matched via `time`: the value reached a shell that slept. A fixed
        // delay does not scale with the x2 shape, so the issue is firm.
        Fixture::new(
            check,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get(SEARCH, &[]),
            "q",
            cmd_sleepy(q()),
        )
        .scale(CMDI_SCALE)
        .oast(OastMode::Never)
        .evidence(Evidence::Timing),
        // Matched via `callback`: the shell ran the curl/dig/… shape and the
        // target looked up / fetched the planted Oracle host (dns + http ->
        // certain).
        Fixture::new(
            check,
            "tp_callback",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Certain))),
            get(SEARCH, &[]),
            "q",
            cmd_fetcher(),
        )
        .scale(CMDI_SCALE)
        .oast(OastMode::Prompt(BOTH_OAST))
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1")
        .evidence(Evidence::Oast),
        // The safe twin: the value is argv data, not a shell string — no delay,
        // no callback, no error. With an Oracle attached and no interaction the
        // run is INCONCLUSIVE (a miss is never "safe"), never NotMatched.
        Fixture::new(
            check,
            "twin",
            Case::Twin,
            Expect::Inconclusive,
            get(SEARCH, &[]),
            "q",
            cmd_argv(q()),
        )
        .scale(CMDI_SCALE)
        .oast(OastMode::Never)
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1"),
        // No Oracle backend: the out-of-band leg can send nothing, so the whole
        // run is inconclusive before anything goes out — never "safe".
        Fixture::new(
            check,
            "inconclusive_no_oracle",
            Case::Trap("oracle-off"),
            Expect::InconclusiveBecause("Oracle is not running"),
            get(SEARCH, &[]),
            "q",
            cmd_argv(q()),
        )
        .oast(OastMode::Off),
        // Budget cap: a benign target, `max_requests` patched below the payload
        // set — the run ends inconclusive, never "clean".
        Fixture::new(
            check,
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            get(SEARCH, &[]),
            "q",
            cmd_argv(q()),
        )
        .scale(CMDI_SCALE)
        .oast(OastMode::Never)
        .patch("max_requests = 30", "max_requests = 8")
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1"),
    ]
}

/// Every `command-injection-signal` (active) fixture: the shared detection set
/// plus the grading, lead and FP-trap cases.
fn command_injection_signal() -> Vec<Fixture> {
    let q = || Src::Query("q");
    let mut v = cmdi_common(CMDI);
    v.extend([
        // The error-text lead on its own: new shell parser text the baseline
        // did not show. The capped `new_only` signature grades it tentative — a
        // lead, never a finding on its own.
        Fixture::new(
            CMDI,
            "var_error_text_lead",
            Case::Variant("error-lead"),
            Expect::Fire(Some(grade(Severity::High, Band::Tentative))),
            get(SEARCH, &[]),
            "q",
            cmd_error_lead(q(), SHELL_ERR),
        )
        .scale(CMDI_SCALE)
        .oast(OastMode::Never)
        .evidence(Evidence::Span("/bin/sh")),
        // Callback via a JSON body value (context coverage).
        Fixture::new(
            CMDI,
            "var_callback_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json("/app/1/run", r#"{"job":{"cmd":"hello"}}"#, &[]),
            "cmd",
            cmd_fetcher(),
        )
        .scale(CMDI_SCALE)
        .oast(OastMode::Prompt(BOTH_OAST))
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1")
        .evidence(Evidence::Oast),
        // Time via a custom header value (context coverage).
        Fixture::new(
            CMDI,
            "var_time_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get(SEARCH, &["X-Hexe-Note: hello"]),
            "X-Hexe-Note",
            cmd_sleepy(Src::Header("X-Hexe-Note")),
        )
        .scale(CMDI_SCALE)
        .oast(OastMode::Never)
        .evidence(Evidence::Timing),
        // FP trap: a docs page that quotes the shell error on EVERY request
        // (baseline included) — `new_only` subtracts it, so no lead fires.
        Fixture::new(
            CMDI,
            "trap_quoted_error",
            Case::Trap("quoted-error"),
            Expect::NoIssue,
            get(SEARCH, &[]),
            "q",
            app(|_req, _ctx| {
                Reply::ok(format!(
                    "<h2>Troubleshooting</h2><p>If you see this, contact support:</p><pre>{SHELL_ERR}</pre>"
                ))
            }),
        )
        .scale(CMDI_SCALE)
        .oast(OastMode::Never)
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1"),
        // FP trap: the planted host is echoed but never fetched or resolved —
        // reflection is not a callback.
        Fixture::new(
            CMDI,
            "trap_echo_host",
            Case::Trap("echo-host"),
            Expect::NoIssue,
            get(SEARCH, &[]),
            "q",
            cmd_reflect_host(q()),
        )
        .scale(CMDI_SCALE)
        .oast(OastMode::Prompt(BOTH_OAST))
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1"),
        // FP trap: another family's error text on an injected value — the shell
        // signature patterns must not fire on it.
        Fixture::new(
            CMDI,
            "trap_other_family",
            Case::Trap("other-family"),
            Expect::NoIssue,
            get(SEARCH, &[]),
            "q",
            cmd_error_lead(q(), SHELL_OTHER_ERR),
        )
        .scale(CMDI_SCALE)
        .oast(OastMode::Never)
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1"),
        // FP trap: slow for everyone, baseline included — no delay beyond the
        // baseline, so the time leg does not fire.
        Fixture::new(
            CMDI,
            "trap_slow_baseline",
            Case::Trap("slow-baseline"),
            Expect::NoIssue,
            get(SEARCH, &[]),
            "q",
            app(|_req, ctx| Reply::ok(RESULTS).delayed(ctx.ms(6_000.0))),
        )
        .scale(CMDI_SCALE)
        .oast(OastMode::Never)
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1"),
        // FP trap: jitter well under the threshold — not a delay.
        Fixture::new(
            CMDI,
            "trap_jitter",
            Case::Trap("jitter"),
            Expect::NoIssue,
            get(SEARCH, &[]),
            "q",
            jitter_real(app(|_req, _ctx| Reply::ok(RESULTS)), 200.0, 150.0),
        )
        .scale(0.12)
        .oast(OastMode::Never)
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1"),
        // A response cut at the client's size limit on a probe is not judged.
        Fixture::new(
            CMDI,
            "inconclusive_truncated",
            Case::Trap("truncated"),
            Expect::InconclusiveBecause("size limit"),
            get(SEARCH, &[]),
            "q",
            app(move |req, _ctx| {
                if has_shell_metachar(&req.query("q").unwrap_or_default()) {
                    huge()
                } else {
                    Reply::ok(RESULTS)
                }
            }),
        )
        .scale(CMDI_SCALE)
        .oast(OastMode::Never)
        .client_cap(TRUNC_CAP)
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1"),
        Fixture::na(
            CMDI,
            "var_second_order",
            Case::Variant("second-order"),
            "the check does not claim second-order errors",
        ),
    ]);
    v
}

/// Every `command-injection-intrusive` fixture: the shared detection set (the
/// intrusive shapes carry quote breakouts and Windows waits, but detect the
/// same way).
fn command_injection_intrusive() -> Vec<Fixture> {
    cmdi_common(CMDI_INTRUSIVE)
}

/// Every SR3 fixture in this file (ldap + command-injection active/intrusive).
pub fn all() -> Vec<Fixture> {
    let mut v = ldap_injection_signal();
    v.extend(command_injection_signal());
    v.extend(command_injection_intrusive());
    v
}

mod ldap_injection_signal_tests {
    crate::fixture_tests!(
        "ldap-injection-signal";
        tp, twin, trap_generic_error, trap_quoted_error, trap_random_500, trap_waf,
        trap_other_family, trap_dynamic, var_nested_json, var_form, var_cookie, var_header,
        var_encoded, var_content_type, var_generic_pattern_lowered, inconclusive_truncated,
        budget_cut
    );
    crate::standard_tests!("ldap-injection-signal");
}

mod command_injection_signal_tests {
    crate::fixture_tests!(
        "command-injection-signal";
        tp, tp_callback, twin, inconclusive_no_oracle, budget_cut,
        var_error_text_lead, var_callback_json, var_time_header, trap_quoted_error,
        trap_echo_host, trap_other_family, trap_slow_baseline, trap_jitter,
        inconclusive_truncated
    );
    crate::standard_tests!("command-injection-signal");
}

mod command_injection_intrusive_tests {
    crate::fixture_tests!(
        "command-injection-intrusive";
        tp, tp_callback, twin, inconclusive_no_oracle, budget_cut
    );
    crate::standard_tests!("command-injection-intrusive");
}
