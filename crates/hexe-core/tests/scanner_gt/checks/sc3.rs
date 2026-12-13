//! SC3 out-of-band checks (plan §6): `external-interaction`,
//! `blind-injection-oast`, `rendered-fetch`, `mail-interaction`,
//! `canary-oracle`. All use the Oracle mock (`MemoryBackend::simulate`
//! driven by the fixture app when the value **at the point** carries a
//! minted label on the mock's domain `oast.test`). A miss is `Inconclusive`,
//! never clean. The common traps (plan §6): another payload id, a stale
//! label, a DNS-only resolver prefetch stamped before the probe, the Oracle
//! down mid-scan, the Oracle off (0 probes). The common variants: dns only,
//! http only, the label in nested JSON, a header, a cookie.
//!
//! Every check's wait is patched to 1 s with the wildcard patch
//! (`ANY_OAST_WAIT`), whatever wait the check ships. The late-hit, `smtp`
//! channel and `oast` profile cases are in `sc3_engine.rs`.

use hexe_core::findings::Severity;
use hexe_core::oast::InteractionKind;

use crate::apps::jitter_real;
use crate::fixture::{
    app, get, grade, post_form, post_json, AppFactory, Band, Case, Evidence, Expect, Fixture,
    ANY_OAST_WAIT,
};
use crate::req::Src;
use crate::server::{OastMode, Reply, OAST_DOMAIN};

/// dns + http.
pub const BOTH: &[InteractionKind] = &[InteractionKind::Dns, InteractionKind::Http];
pub(super) const DNS: &[InteractionKind] = &[InteractionKind::Dns];
pub(super) const HTTP: &[InteractionKind] = &[InteractionKind::Http];
pub(super) const SMTP: &[InteractionKind] = &[InteractionKind::Smtp];

/// The time scale of the delay cases (as `timing.rs`: 5000 ms → 500 ms).
const SCALE: f64 = 0.1;
/// Three times a 5000 ms threshold (unscaled).
const DELAY_MS: f64 = 15_000.0;
/// A SQL error text (the `error-dialect-sql` family's classic shape).
const SQL_ERR: &str = "You have an error in your SQL syntax; check the manual that corresponds \
     to your MySQL server version for the right syntax to use near '' at line 1";
/// What a signature member must find.
const SQL_NEEDLE: &str = "error in your SQL syntax";

/// True when the value at `src` carries a label on the mock's domain.
pub(super) fn labelled(src: &Src, req: &crate::req::Req) -> bool {
    src.get(req).unwrap_or_default().contains(OAST_DOMAIN)
}

/// Hands the value at `src` to the Oracle mock (fetch, lookup or mail,
/// per the fixture's `OastMode`) when it carries a label.
pub(super) fn fetch_from(src: Src, page: &'static str) -> AppFactory {
    app(move |req, ctx| {
        if labelled(&src, req) {
            ctx.oast_react(req);
        }
        Reply::ok(page)
    })
}

/// Accepts the value, never uses it (the safe twin).
pub(super) fn ignore(page: &'static str) -> AppFactory {
    app(move |_req, _ctx| Reply::ok(page))
}

/// Echoes the value at `src` in the page; `react` also hands it to the
/// Oracle mock.
pub(super) fn echo_from(src: Src, react: bool) -> AppFactory {
    app(move |req, ctx| {
        let v = src.get(req).unwrap_or_default();
        if react && v.contains(OAST_DOMAIN) {
            ctx.oast_react(req);
        }
        // Echoed as a template engine escapes text: `& < > " '` only. A
        // label (`[a-z0-9.]`) is unchanged by that, which is the point of
        // the D1 note on `trap_encoded`; the earlier `html_encode` (every
        // non-alphanumeric to `&#NN;`) is the harness's "encoded" trap
        // helper and turned the dots into `&#46;` (QA, SC3 dispute 1).
        Reply::ok(format!(
            "<html><body><p>Saved: {}</p></body></html>",
            text_escape(&v)
        ))
    })
}

/// HTML text escaping as template engines do it (`& < > " '`).
pub(super) fn text_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// An out-of-band fixture: the Oracle mock in `mode`, the wait patched to 1 s.
#[allow(clippy::too_many_arguments)]
pub(super) fn oob(
    check: &'static str,
    slug: &'static str,
    case: Case,
    expect: Expect,
    request: String,
    point: &'static str,
    factory: AppFactory,
    mode: OastMode,
) -> Fixture {
    Fixture::new(check, slug, case, expect, request, point, factory)
        .oast(mode)
        .patch(ANY_OAST_WAIT, "oast_wait_secs = 1")
}

/// The common SC3 traps (plan §6) for `check` at `request`/`point` with a
/// fetching app: each is `Inconclusive`.
fn common_traps(
    check: &'static str,
    request: &dyn Fn() -> String,
    point: &'static str,
    factory: &dyn Fn() -> AppFactory,
) -> Vec<Fixture> {
    [
        ("trap_other_payload_id", "other-id", OastMode::OtherId),
        ("trap_stale_label", "stale", OastMode::Stale),
        ("trap_prefetch_before_probe", "prefetch", OastMode::Prefetch),
        ("trap_oracle_down", "oracle-down", OastMode::Outage),
        ("trap_oracle_off", "oracle-off", OastMode::Off),
    ]
    .into_iter()
    .map(|(slug, kind, mode)| {
        oob(
            check,
            slug,
            Case::Trap(kind),
            Expect::Inconclusive,
            request(),
            point,
            factory(),
            mode,
        )
    })
    .collect()
}

// --- external-interaction ---------------------------------------------------

const EXT: &str = "external-interaction";
const FETCH: &str = "/app/1/fetch?url=https://cdn.shop.test/a.png";
const PREVIEW: &str = "<p>preview generated</p>";

/// The `external-interaction` fixtures.
pub fn external_interaction() -> Vec<Fixture> {
    let q = || Src::Query("url");
    let tp_req = || get(FETCH, &[]);
    let mut v = vec![
        oob(
            EXT,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Medium, Band::Certain))),
            tp_req(),
            "url",
            fetch_from(q(), PREVIEW),
            OastMode::Prompt(BOTH),
        )
        .evidence(Evidence::OastKinds(HTTP)),
        // The URL is validated and never fetched.
        oob(
            EXT,
            "twin",
            Case::Twin,
            Expect::Inconclusive,
            tp_req(),
            "url",
            ignore("<p>link saved</p>"),
            OastMode::Never,
        ),
        // Not URL-like: the value-shape precondition holds the check back
        // before anything is sent (0 requests, see `not_url_like_sends_nothing`).
        oob(
            EXT,
            "trap_not_url_like",
            Case::Trap("not-url-like"),
            Expect::NotApplicable,
            get("/app/1/fetch?url=hello", &[]),
            "url",
            fetch_from(q(), PREVIEW),
            OastMode::Prompt(BOTH),
        ),
        oob(
            EXT,
            "var_dns_only",
            Case::Variant("dns-only"),
            // Plan §20.3: dns alone is low · firm.
            Expect::Fire(Some(grade(Severity::Low, Band::Firm))),
            tp_req(),
            "url",
            fetch_from(q(), PREVIEW),
            OastMode::Prompt(DNS),
        )
        .evidence(Evidence::OastKinds(DNS)),
        oob(
            EXT,
            "var_http_only",
            Case::Variant("http-only"),
            Expect::Fire(Some(grade(Severity::Medium, Band::Certain))),
            tp_req(),
            "url",
            fetch_from(q(), PREVIEW),
            OastMode::Prompt(HTTP),
        )
        .evidence(Evidence::OastKinds(HTTP)),
        oob(
            EXT,
            "var_referer",
            Case::Variant("referer"),
            Expect::Fire(None),
            get("/app/1/page", &["Referer: https://shop.test/home"]),
            "Referer",
            fetch_from(Src::Header("Referer"), PREVIEW),
            OastMode::Prompt(BOTH),
        ),
        oob(
            EXT,
            "var_scheme_less_host",
            Case::Variant("scheme-less-host"),
            Expect::Fire(None),
            get("/app/1/fetch?site=cdn.shop.test", &[]),
            "site",
            fetch_from(Src::Query("site"), PREVIEW),
            OastMode::Prompt(BOTH),
        ),
        oob(
            EXT,
            "var_host_header",
            Case::Variant("host-header"),
            Expect::Fire(None),
            get("/app/1/page", &[]),
            "Host",
            fetch_from(Src::Header("Host"), PREVIEW),
            OastMode::Prompt(BOTH),
        ),
        oob(
            EXT,
            "var_forwarded_host",
            Case::Variant("forwarding-header"),
            Expect::Fire(None),
            get("/app/1/page", &["X-Forwarded-Host: cdn.shop.test"]),
            "X-Forwarded-Host",
            fetch_from(Src::Header("X-Forwarded-Host"), PREVIEW),
            OastMode::Prompt(BOTH),
        ),
        oob(
            EXT,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json(
                "/app/1/hooks",
                r#"{"hook":{"target":{"url":"https://cdn.shop.test/a.png"}}}"#,
                &[],
            ),
            "url",
            fetch_from(Src::Json("url"), PREVIEW),
            OastMode::Prompt(BOTH),
        ),
        oob(
            EXT,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get(
                "/app/1/page",
                &["X-Callback-Url: https://cdn.shop.test/hook"],
            ),
            "X-Callback-Url",
            fetch_from(Src::Header("X-Callback-Url"), PREVIEW),
            OastMode::Prompt(BOTH),
        ),
        oob(
            EXT,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            get(
                "/app/1/page",
                &["Cookie: avatar=https://cdn.shop.test/a.png"],
            ),
            "avatar",
            fetch_from(Src::Cookie("avatar"), PREVIEW),
            OastMode::Prompt(BOTH),
        ),
    ];
    v.extend(common_traps(EXT, &tp_req, "url", &|| {
        fetch_from(q(), PREVIEW)
    }));
    v
}

mod external_interaction_tests {
    crate::fixture_tests!("external-interaction"; adv_trap_version_number, adv_var_protocol_relative, adv_var_ip_literal, adv_var_outage_recovers, adv_var_duplicate_hits, adv_trap_smtp_only, tp, twin, trap_not_url_like,
        trap_other_payload_id, trap_stale_label, trap_prefetch_before_probe, trap_oracle_down,
        trap_oracle_off, var_dns_only, var_http_only, var_referer, var_scheme_less_host,
        var_host_header, var_forwarded_host, var_nested_json, var_header, var_cookie);
    crate::standard_tests!("external-interaction");

    /// The value-shape precondition: a value that is not URL- or host-like
    /// is `NotApplicable` with 0 requests.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn not_url_like_sends_nothing() {
        crate::assert::sends_nothing("external-interaction", "trap_not_url_like").await;
    }

    /// Oracle off: inconclusive with 0 probes sent.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn oracle_off_sends_nothing() {
        crate::assert::sends_nothing("external-interaction", "trap_oracle_off").await;
    }
}

// --- blind-injection-oast ---------------------------------------------------

const BLIND: &str = "blind-injection-oast";
const SEARCH: &str = "/app/1/search?q=hello";
const RESULTS: &str = crate::apps::RESULTS;

/// The `blind-injection-oast` fixtures.
pub fn blind_injection_oast() -> Vec<Fixture> {
    let q = || Src::Query("q");
    let tp_req = || get(SEARCH, &[]);
    let mut v = vec![
        // TP 1: the backend looks the label up / fetches it.
        oob(
            BLIND,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Certain))),
            tp_req(),
            "q",
            fetch_from(q(), RESULTS),
            OastMode::Prompt(BOTH),
        )
        .evidence(Evidence::Oast),
        // A delay alone is `time-delay`'s job (plan §20.1): this check has no
        // time member, so the labelled value delaying every response with no
        // callback and no error text is a miss (inconclusive, never clean).
        oob(
            BLIND,
            "trap_delay_only",
            Case::Trap("delay-only"),
            Expect::Inconclusive,
            tp_req(),
            "q",
            app(|req, ctx| {
                let r = Reply::ok(RESULTS);
                if labelled(&Src::Query("q"), req) {
                    r.delayed(ctx.ms(DELAY_MS))
                } else {
                    r
                }
            }),
            OastMode::Never,
        )
        .scale(SCALE),
        // TP 2: no callback, no delay, but the labelled value gives a
        // database error the baseline does not have.
        oob(
            BLIND,
            "tp_error_text",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Tentative))),
            tp_req(),
            "q",
            app(|req, _ctx| {
                if labelled(&Src::Query("q"), req) {
                    Reply::new(
                        500,
                        format!("<html><body><pre>{SQL_ERR}</pre></body></html>"),
                    )
                } else {
                    Reply::ok(RESULTS)
                }
            }),
            OastMode::Never,
        )
        .evidence(Evidence::Span(SQL_NEEDLE)),
        oob(
            BLIND,
            "twin",
            Case::Twin,
            Expect::Inconclusive,
            tp_req(),
            "q",
            ignore(RESULTS),
            OastMode::Never,
        )
        .scale(SCALE),
        // ±150 ms around 200 ms with a 600 ms threshold (scale 0.12).
        oob(
            BLIND,
            "trap_jitter",
            Case::Trap("jitter"),
            Expect::Inconclusive,
            tp_req(),
            "q",
            jitter_real(ignore(RESULTS), 200.0, 150.0),
            OastMode::Never,
        )
        .scale(0.12),
        // A help page that always quotes the error text.
        oob(
            BLIND,
            "trap_quoted_error",
            Case::Trap("quoted-error"),
            Expect::Inconclusive,
            tp_req(),
            "q",
            app(|_req, _ctx| {
                Reply::ok(format!(
                    "<html><body><h1>Troubleshooting</h1><p>If you see \"{SQL_ERR}\", \
                     contact support.</p></body></html>"
                ))
            }),
            OastMode::Never,
        ),
        oob(
            BLIND,
            "var_dns_only",
            Case::Variant("dns-only"),
            Expect::Fire(None),
            tp_req(),
            "q",
            fetch_from(q(), RESULTS),
            OastMode::Prompt(DNS),
        )
        .evidence(Evidence::OastKinds(DNS)),
        oob(
            BLIND,
            "var_http_only",
            Case::Variant("http-only"),
            Expect::Fire(None),
            tp_req(),
            "q",
            fetch_from(q(), RESULTS),
            OastMode::Prompt(HTTP),
        )
        .evidence(Evidence::OastKinds(HTTP)),
        oob(
            BLIND,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json("/app/1/search", r#"{"filter":{"meta":{"q":"hello"}}}"#, &[]),
            "q",
            fetch_from(Src::Json("q"), RESULTS),
            OastMode::Prompt(BOTH),
        ),
        oob(
            BLIND,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get(SEARCH, &["X-Hexe-Note: hello"]),
            "X-Hexe-Note",
            fetch_from(Src::Header("X-Hexe-Note"), RESULTS),
            OastMode::Prompt(BOTH),
        ),
        oob(
            BLIND,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            get(SEARCH, &["Cookie: pref=hello"]),
            "pref",
            fetch_from(Src::Cookie("pref"), RESULTS),
            OastMode::Prompt(BOTH),
        ),
    ];
    v.extend(common_traps(BLIND, &tp_req, "q", &|| {
        fetch_from(q(), RESULTS)
    }));
    v
}

mod blind_injection_oast_tests {
    crate::fixture_tests!("blind-injection-oast"; adv_trap_generic_500, adv_trap_error_everywhere, adv_var_error_and_callback, tp, trap_delay_only, tp_error_text, twin,
        trap_jitter, trap_quoted_error, trap_other_payload_id, trap_stale_label,
        trap_prefetch_before_probe, trap_oracle_down, trap_oracle_off, var_dns_only,
        var_http_only, var_nested_json, var_header, var_cookie);
    crate::standard_tests!("blind-injection-oast");

    /// Oracle off: inconclusive with 0 probes sent (also no delay or error
    /// probes: the check plants the label, so it needs the Oracle).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn oracle_off_sends_nothing() {
        crate::assert::sends_nothing("blind-injection-oast", "trap_oracle_off").await;
    }
}

// --- rendered-fetch ---------------------------------------------------------

const RENDER: &str = "rendered-fetch";
const PROFILE: &str = "/app/1/profile";
const SAVED: &str = "<p>profile saved</p>";

/// The `rendered-fetch` fixtures (in-window cases; the late hits are in
/// `sc3_engine.rs`).
pub fn rendered_fetch() -> Vec<Fixture> {
    let f = || Src::Form("website");
    let tp_req = || post_form(PROFILE, "website=https://shop.test/me", &[]);
    let mut v = vec![
        oob(
            RENDER,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Medium, Band::Certain))),
            tp_req(),
            "website",
            fetch_from(f(), SAVED),
            OastMode::Prompt(HTTP),
        )
        .evidence(Evidence::Oast),
        oob(
            RENDER,
            "twin",
            Case::Twin,
            Expect::Inconclusive,
            tp_req(),
            "website",
            ignore(SAVED),
            OastMode::Never,
        ),
        // The renderer fetches after the run's wait: the run itself is
        // inconclusive (the late issue comes from its watch).
        oob(
            RENDER,
            "trap_late_in_run",
            Case::Trap("late"),
            Expect::Inconclusive,
            tp_req(),
            "website",
            fetch_from(f(), SAVED),
            OastMode::Late,
        ),
        oob(
            RENDER,
            "var_dns_only",
            Case::Variant("dns-only"),
            Expect::Fire(None),
            tp_req(),
            "website",
            fetch_from(f(), SAVED),
            OastMode::Prompt(DNS),
        ),
        oob(
            RENDER,
            "var_http_only",
            Case::Variant("http-only"),
            Expect::Fire(None),
            tp_req(),
            "website",
            fetch_from(f(), SAVED),
            OastMode::Prompt(HTTP),
        ),
        oob(
            RENDER,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json(
                PROFILE,
                r#"{"user":{"links":{"website":"https://shop.test/me"}}}"#,
                &[],
            ),
            "website",
            fetch_from(Src::Json("website"), SAVED),
            OastMode::Prompt(BOTH),
        ),
        oob(
            RENDER,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            post_form(
                PROFILE,
                "name=alice",
                &["X-Avatar-Url: https://shop.test/a.png"],
            ),
            "X-Avatar-Url",
            fetch_from(Src::Header("X-Avatar-Url"), SAVED),
            OastMode::Prompt(BOTH),
        ),
        oob(
            RENDER,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            post_form(
                PROFILE,
                "name=alice",
                &["Cookie: banner=https://shop.test/b.png"],
            ),
            "banner",
            fetch_from(Src::Cookie("banner"), SAVED),
            OastMode::Prompt(BOTH),
        ),
    ];
    v.extend(common_traps(RENDER, &tp_req, "website", &|| {
        fetch_from(f(), SAVED)
    }));
    v
}

mod rendered_fetch_tests {
    crate::fixture_tests!("rendered-fetch"; adv_trap_smtp_only, tp, twin, trap_late_in_run,
        trap_other_payload_id, trap_stale_label, trap_prefetch_before_probe, trap_oracle_down,
        trap_oracle_off, var_dns_only, var_http_only, var_nested_json, var_header, var_cookie);
    crate::standard_tests!("rendered-fetch");

    /// Oracle off: inconclusive with 0 probes sent.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn oracle_off_sends_nothing() {
        crate::assert::sends_nothing("rendered-fetch", "trap_oracle_off").await;
    }
}

// --- mail-interaction -------------------------------------------------------

const MAIL: &str = "mail-interaction";
const INVITE: &str = "/app/1/invite";
const SENT: &str = "<p>invitation sent</p>";

/// The `mail-interaction` fixtures.
pub fn mail_interaction() -> Vec<Fixture> {
    let f = || Src::Form("email");
    let tp_req = || post_form(INVITE, "email=alice@shop.test", &[]);
    let mut v = vec![
        oob(
            MAIL,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Low, Band::Certain))),
            tp_req(),
            "email",
            fetch_from(f(), SENT),
            OastMode::Prompt(SMTP),
        )
        .evidence(Evidence::OastKinds(SMTP)),
        oob(
            MAIL,
            "twin",
            Case::Twin,
            Expect::Inconclusive,
            tp_req(),
            "email",
            ignore(SENT),
            OastMode::Never,
        ),
        // Only the MX lookup, no mail: a lead, low and tentative
        // ("address resolved, no mail").
        oob(
            MAIL,
            "trap_dns_mx_only",
            Case::Trap("dns-mx-only"),
            Expect::Fire(Some(grade(Severity::Low, Band::Tentative))),
            tp_req(),
            "email",
            fetch_from(f(), SENT),
            OastMode::Prompt(DNS),
        )
        .evidence(Evidence::OastKinds(DNS)),
        // Not email-like: the value-shape precondition holds the check back
        // before anything is sent.
        oob(
            MAIL,
            "trap_not_email_like",
            Case::Trap("not-email-like"),
            Expect::NotApplicable,
            post_form(INVITE, "email=alice", &[]),
            "email",
            fetch_from(f(), SENT),
            OastMode::Prompt(SMTP),
        ),
        oob(
            MAIL,
            "var_dns_and_smtp",
            Case::Variant("dns-and-smtp"),
            Expect::Fire(Some(grade(Severity::Low, Band::Certain))),
            tp_req(),
            "email",
            fetch_from(f(), SENT),
            OastMode::Prompt(&[InteractionKind::Dns, InteractionKind::Smtp]),
        )
        .evidence(Evidence::OastKinds(SMTP)),
        Fixture::na(
            MAIL,
            "var_http_only",
            Case::Variant("http-only"),
            "an http fetch of the mail domain is not mail; `mail-interaction` listens on smtp \
             (dns for the tentative lead)",
        ),
        oob(
            MAIL,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json(
                INVITE,
                r#"{"user":{"contact":{"email":"alice@shop.test"}}}"#,
                &[],
            ),
            "email",
            fetch_from(Src::Json("email"), SENT),
            OastMode::Prompt(SMTP),
        ),
        oob(
            MAIL,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            post_form(INVITE, "name=alice", &["X-Notify-Email: alice@shop.test"]),
            "X-Notify-Email",
            fetch_from(Src::Header("X-Notify-Email"), SENT),
            OastMode::Prompt(SMTP),
        ),
        oob(
            MAIL,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            post_form(
                INVITE,
                "name=alice",
                &["Cookie: last_email=alice@shop.test"],
            ),
            "last_email",
            fetch_from(Src::Cookie("last_email"), SENT),
            OastMode::Prompt(SMTP),
        ),
    ];
    v.extend(common_traps(MAIL, &tp_req, "email", &|| {
        fetch_from(f(), SENT)
    }));
    v
}

mod mail_interaction_tests {
    crate::fixture_tests!("mail-interaction"; adv_trap_domain_only, adv_trap_local_part_only, adv_var_plus_tag, adv_trap_http_only, tp, twin, trap_dns_mx_only,
        trap_not_email_like, var_dns_and_smtp, var_nested_json, var_header, var_cookie,
        trap_other_payload_id, trap_stale_label, trap_prefetch_before_probe, trap_oracle_down,
        trap_oracle_off);
    crate::standard_tests!("mail-interaction");

    /// The value-shape precondition: a value that is not email-like is
    /// `NotApplicable` with 0 requests.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn not_email_like_sends_nothing() {
        crate::assert::sends_nothing("mail-interaction", "trap_not_email_like").await;
    }

    /// Oracle off: inconclusive with 0 probes sent.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn oracle_off_sends_nothing() {
        crate::assert::sends_nothing("mail-interaction", "trap_oracle_off").await;
    }
}

// --- canary-oracle ----------------------------------------------------------

const CANARY: &str = "canary-oracle";
const NOTE: &str = "/app/1/note?text=hello";

/// The `canary-oracle` fixtures: one token that is both an in-band canary
/// (reflected) and an OAST label (called back).
pub fn canary_oracle() -> Vec<Fixture> {
    let q = || Src::Query("text");
    let tp_req = || get(NOTE, &[]);
    let info_firm = Expect::Fire(Some(grade(Severity::Info, Band::Firm)));
    let mut v = vec![
        // TP-callback: no reflection, a callback.
        oob(
            CANARY,
            "tp",
            Case::Tp,
            info_firm.clone(),
            tp_req(),
            "text",
            fetch_from(q(), "<p>note saved</p>"),
            OastMode::Prompt(BOTH),
        )
        .evidence(Evidence::Oast),
        // TP-reflect: the token comes back in the page, no callback.
        oob(
            CANARY,
            "tp_reflect",
            Case::Tp,
            info_firm.clone(),
            tp_req(),
            "text",
            echo_from(q(), false),
            OastMode::Never,
        )
        .evidence(Evidence::Span(OAST_DOMAIN)),
        // Both: one issue with both evidence kinds (dedup inside the run).
        oob(
            CANARY,
            "tp_both",
            Case::Tp,
            info_firm,
            tp_req(),
            "text",
            echo_from(q(), true),
            OastMode::Prompt(BOTH),
        )
        .issues(1)
        .evidence(Evidence::SpanAndOast(OAST_DOMAIN)),
        oob(
            CANARY,
            "twin",
            Case::Twin,
            Expect::Inconclusive,
            tp_req(),
            "text",
            ignore("<p>note saved</p>"),
            OastMode::Never,
        ),
        Fixture::na(
            CANARY,
            "trap_encoded",
            Case::Trap("encoded"),
            "the token is a DNS label (letters, digits, dots): HTML, URL and JSON escaping \
             leave it unchanged, so an encoded echo cannot be told apart (as D1)",
        ),
        oob(
            CANARY,
            "var_dns_only",
            Case::Variant("dns-only"),
            Expect::Fire(None),
            tp_req(),
            "text",
            fetch_from(q(), "<p>note saved</p>"),
            OastMode::Prompt(DNS),
        ),
        oob(
            CANARY,
            "var_http_only",
            Case::Variant("http-only"),
            Expect::Fire(None),
            tp_req(),
            "text",
            fetch_from(q(), "<p>note saved</p>"),
            OastMode::Prompt(HTTP),
        ),
        oob(
            CANARY,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json("/app/1/note", r#"{"note":{"body":{"text":"hello"}}}"#, &[]),
            "text",
            echo_from(Src::Json("text"), false),
            OastMode::Never,
        ),
        oob(
            CANARY,
            "var_header",
            Case::Variant("header"),
            Expect::Fire(None),
            get("/app/1/note", &["X-Hexe-Note: hello"]),
            "X-Hexe-Note",
            fetch_from(Src::Header("X-Hexe-Note"), "<p>note saved</p>"),
            OastMode::Prompt(BOTH),
        ),
        oob(
            CANARY,
            "var_cookie",
            Case::Variant("cookie"),
            Expect::Fire(None),
            get("/app/1/note", &["Cookie: pref=hello"]),
            "pref",
            echo_from(Src::Cookie("pref"), false),
            OastMode::Never,
        ),
    ];
    v.extend(common_traps(CANARY, &tp_req, "text", &|| {
        fetch_from(q(), "<p>note saved</p>")
    }));
    v
}

mod canary_oracle_tests {
    crate::fixture_tests!("canary-oracle"; adv_var_reflect_in_header, adv_trap_reflect_oracle_off, adv_trap_foreign_label_in_page, tp, tp_reflect, tp_both, twin, var_dns_only,
        var_http_only, var_nested_json, var_header, var_cookie, trap_other_payload_id,
        trap_stale_label, trap_prefetch_before_probe, trap_oracle_down, trap_oracle_off);
    crate::standard_tests!("canary-oracle");

    /// Oracle off: inconclusive with 0 probes sent (the token is an OAST
    /// label, so even the reflect half needs the Oracle).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn oracle_off_sends_nothing() {
        crate::assert::sends_nothing("canary-oracle", "trap_oracle_off").await;
    }
}

/// Every SC3 fixture.
pub fn all() -> Vec<Fixture> {
    let mut v = external_interaction();
    v.extend(blind_injection_oast());
    v.extend(rendered_fetch());
    v.extend(mail_interaction());
    v.extend(canary_oracle());
    v.extend(super::sc3_adv::all());
    v
}
