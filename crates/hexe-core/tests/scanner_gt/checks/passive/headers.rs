//! Response-header hygiene (plan §5): `hsts-missing`, `hsts-weak` (SR5),
//! `csp-missing`, `csp-weak`, `framing-missing`, `referrer-policy-missing`,
//! `content-sniffing-allowed` (SR5), `permissions-policy-missing` (SR5),
//! `http-no-https-redirect`, `version-banner`, `broad-allow`.

use hexe_core::findings::Severity;
use hexe_core::net::Scheme;

use crate::fixture::{get, grade, Band, Case, Expect, HOST};
use crate::passive::{
    hardened_but, html, in_req, in_resp, json, resp, session_value, Ex, PassiveFixture as F,
    HARDENED, PAGE,
};

fn fire(s: Severity, b: Band) -> Expect {
    Expect::Fire(Some(grade(s, b)))
}

const FIRE: Expect = Expect::Fire(None);
const QUIET: Expect = Expect::Quiet;
const HEAD: &str = "HTTP/1.1 200 OK";

/// `hsts-missing` (TOML; low · certain).
pub fn hsts_missing() -> Vec<F> {
    let c = "hsts-missing";
    let no_hsts = || html(&hardened_but(&["Strict-Transport-Security"], &[]), PAGE);
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Low, Band::Certain),
            Ex::https(get("/", &[]), no_hsts()),
        )
        .evidence(in_resp(HEAD)),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(get("/", &[]), html(HARDENED, PAGE)),
        ),
        F::new(
            c,
            "trap_plain_http",
            Case::Trap("plain-http"),
            QUIET,
            Ex::http(get("/", &[]), no_hsts()),
        ),
        F::new(
            c,
            "trap_header_case",
            Case::Trap("header-case"),
            QUIET,
            Ex::https(
                get("/", &[]),
                html(
                    &hardened_but(
                        &["Strict-Transport-Security"],
                        &["strict-transport-security: max-age=31536000"],
                    ),
                    PAGE,
                ),
            ),
        ),
        // Reported as "disabled".
        F::new(
            c,
            "var_max_age_zero",
            Case::Variant("max-age-0"),
            FIRE,
            Ex::https(
                get("/", &[]),
                html(
                    &hardened_but(
                        &["Strict-Transport-Security"],
                        &["Strict-Transport-Security: max-age=0"],
                    ),
                    PAGE,
                ),
            ),
        ),
    ]
}

/// `hsts-weak` (native; info · certain for a short max-age, firm for a
/// missing includeSubDomains; SR5 record
/// `docs/design/scanner/checks/hsts-weak.md`). Duplicates: the FIRST STS
/// line wins (RFC 6797 §6.1, as browsers do), and a comma-combined line
/// splits directives like semicolons (RFC 9110 field combining).
pub fn hsts_weak() -> Vec<F> {
    let c = "hsts-weak";
    let with = |sts: &[&'static str]| {
        Ex::https(
            get("/", &[]),
            html(&hardened_but(&["Strict-Transport-Security"], sts), PAGE),
        )
    };
    vec![
        // Matched: present but a short max-age.
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Certain),
            with(&["Strict-Transport-Security: max-age=600"]),
        )
        .evidence(in_resp("max-age=600")),
        // Not matched: the recommended minimum with includeSubDomains.
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            with(&["Strict-Transport-Security: max-age=31536000; includeSubDomains"]),
        ),
        // max-age=0 is "disabled" — the hsts-missing family's case.
        F::new(
            c,
            "trap_max_age_zero",
            Case::Trap("max-age-0"),
            QUIET,
            with(&["Strict-Transport-Security: max-age=0"]),
        ),
        // HSTS over plain HTTP means nothing: quiet.
        F::new(
            c,
            "trap_http_scheme",
            Case::Trap("http-scheme"),
            QUIET,
            Ex::http(
                get("/", &[]),
                html(
                    &hardened_but(
                        &["Strict-Transport-Security"],
                        &["Strict-Transport-Security: max-age=600"],
                    ),
                    PAGE,
                ),
            ),
        ),
        // Malformed: no max-age directive at all.
        F::new(
            c,
            "trap_malformed",
            Case::Trap("malformed"),
            QUIET,
            with(&["Strict-Transport-Security: includeSubDomains"]),
        ),
        // Malformed: an unparseable max-age.
        F::new(
            c,
            "trap_unparseable_max_age",
            Case::Trap("unparseable-max-age"),
            QUIET,
            with(&["Strict-Transport-Security: max-age=abc"]),
        ),
        // Odd case of the name and directives, strong policy: quiet.
        F::new(
            c,
            "trap_header_case",
            Case::Trap("header-case"),
            QUIET,
            with(&["strict-transport-security: Max-Age=31536000; IncludeSubDomains"]),
        ),
        // A quoted max-age at the minimum: recognised, quiet.
        F::new(
            c,
            "trap_quoted_max_age",
            Case::Trap("quoted-max-age"),
            QUIET,
            with(&["Strict-Transport-Security: max-age=\"31536000\"; includeSubDomains"]),
        ),
        // Long max-age but no includeSubDomains: weak (firm — the record's
        // subdomains-in-scope qualifier is not evaluable passively).
        F::new(
            c,
            "var_no_include_subdomains",
            Case::Variant("no-include-subdomains"),
            fire(Severity::Info, Band::Firm),
            with(&["Strict-Transport-Security: max-age=31536000"]),
        ),
        // Short max-age even with includeSubDomains: weak.
        F::new(
            c,
            "var_short_with_include",
            Case::Variant("short-with-include"),
            fire(Severity::Info, Band::Certain),
            with(&["Strict-Transport-Security: max-age=86400; includeSubDomains"]),
        ),
        // Duplicates: the FIRST line wins (RFC 6797 §6.1) — weak first.
        F::new(
            c,
            "var_duplicate_first_weak",
            Case::Variant("duplicate-first-weak"),
            fire(Severity::Info, Band::Certain),
            with(&[
                "Strict-Transport-Security: max-age=600",
                "Strict-Transport-Security: max-age=31536000; includeSubDomains",
            ]),
        ),
        // Duplicates: strong first, weak second — the second is ignored,
        // as a browser ignores it.
        F::new(
            c,
            "trap_duplicate_first_strong",
            Case::Trap("duplicate-first-strong"),
            QUIET,
            with(&[
                "Strict-Transport-Security: max-age=31536000; includeSubDomains",
                "Strict-Transport-Security: max-age=600",
            ]),
        ),
        // Comma-combined duplicates on one line (RFC 9110): the first
        // directive wins, as with separate lines.
        F::new(
            c,
            "var_comma_joined",
            Case::Variant("comma-joined"),
            fire(Severity::Info, Band::Certain),
            with(&["Strict-Transport-Security: max-age=600, max-age=31536000; includeSubDomains"]),
        ),
        // No observed response: incomplete, quiet.
        F::new(
            c,
            "trap_incomplete",
            Case::Trap("incomplete"),
            QUIET,
            Ex {
                scheme: Scheme::Https,
                host: HOST.to_owned(),
                request: get("/", &[]),
                response: None,
            },
        ),
        // Head cut mid-value, unparseable: inconclusive, quiet.
        F::new(
            c,
            "trap_truncated_head",
            Case::Trap("truncated-head"),
            QUIET,
            Ex::https(
                get("/", &[]),
                "HTTP/1.1 200 OK\r\nStrict-Transport-Security: max-age=",
            ),
        ),
    ]
}

/// `csp-missing` (TOML; low · certain).
pub fn csp_missing() -> Vec<F> {
    let c = "csp-missing";
    let no_csp = |add: &[&'static str], body: &str| {
        html(&hardened_but(&["Content-Security-Policy"], add), body)
    };
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Low, Band::Certain),
            Ex::https(get("/", &[]), no_csp(&[], PAGE)),
        )
        .evidence(in_resp(HEAD)),
        F::new(c, "twin", Case::Twin, QUIET, Ex::https(get("/", &[]), html(HARDENED, PAGE))),
        F::new(
            c,
            "trap_non_html",
            Case::Trap("non-html"),
            QUIET,
            Ex::https(
                get("/api/items", &[]),
                json(&hardened_but(&["Content-Security-Policy"], &[]), "{\"items\":[]}"),
            ),
        ),
        F::new(
            c,
            "trap_meta_csp",
            Case::Trap("meta-csp"),
            QUIET,
            Ex::https(
                get("/", &[]),
                no_csp(
                    &[],
                    "<!doctype html><html><head><meta http-equiv=\"Content-Security-Policy\" \
                     content=\"default-src 'self'\"><title>Shop</title></head><body>hi</body></html>",
                ),
            ),
        ),
        F::new(
            c,
            "trap_header_case",
            Case::Trap("header-case"),
            QUIET,
            Ex::https(
                get("/", &[]),
                no_csp(&["content-security-policy: default-src 'self'"], PAGE),
            ),
        ),
        // Fires, noted as report-only.
        F::new(
            c,
            "var_report_only",
            Case::Variant("report-only"),
            FIRE,
            Ex::https(
                get("/", &[]),
                no_csp(
                    &["Content-Security-Policy-Report-Only: default-src 'self'"],
                    PAGE,
                ),
            ),
        ),
    ]
}

/// `csp-weak` (native; low · firm).
pub fn csp_weak() -> Vec<F> {
    let c = "csp-weak";
    let with = |csp: &[&'static str]| {
        Ex::https(
            get("/", &[]),
            html(&hardened_but(&["Content-Security-Policy"], csp), PAGE),
        )
    };
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Low, Band::Firm),
            with(&["Content-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline'"]),
        )
        .evidence(in_resp("'unsafe-inline'")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            with(&["Content-Security-Policy: default-src 'self'; script-src 'self'"]),
        ),
        F::new(
            c,
            "trap_unsafe_inline_with_nonce",
            Case::Trap("nonce"),
            QUIET,
            with(&[
                "Content-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline' 'nonce-hexeN0nce1'",
            ]),
        ),
        F::new(
            c,
            "trap_star_in_img_src",
            Case::Trap("img-src-star"),
            QUIET,
            with(&["Content-Security-Policy: default-src 'self'; img-src *"]),
        ),
        // The only script restriction is the weak one, in the second header.
        F::new(
            c,
            "var_split_headers",
            Case::Variant("two-headers"),
            FIRE,
            with(&[
                "Content-Security-Policy: img-src 'self'",
                "Content-Security-Policy: script-src 'self' 'unsafe-inline'",
            ]),
        ),
        F::new(
            c,
            "var_data_scheme",
            Case::Variant("data-scheme"),
            FIRE,
            with(&["Content-Security-Policy: default-src 'self' data:"]),
        ),
        F::new(
            c,
            "var_star_script",
            Case::Variant("script-src-star"),
            FIRE,
            with(&["content-security-policy: default-src 'self'; script-src *"]),
        ),
        F::new(
            c,
            "var_http_scheme",
            Case::Variant("http-scheme"),
            FIRE,
            with(&["Content-Security-Policy: script-src 'self' http:"]),
        ),
    ]
}

/// `framing-missing` (TOML; info · certain).
pub fn framing_missing() -> Vec<F> {
    let c = "framing-missing";
    let page = |add: &[&'static str]| {
        Ex::https(
            get("/", &[]),
            html(
                &hardened_but(&["X-Frame-Options", "Content-Security-Policy"], add),
                PAGE,
            ),
        )
    };
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Certain),
            page(&["Content-Security-Policy: default-src 'self'"]),
        )
        .evidence(in_resp(HEAD)),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(get("/", &[]), html(HARDENED, PAGE)),
        ),
        F::new(
            c,
            "trap_frame_ancestors",
            Case::Trap("frame-ancestors"),
            QUIET,
            page(&["Content-Security-Policy: default-src 'self'; frame-ancestors 'self'"]),
        ),
        F::new(
            c,
            "trap_non_html",
            Case::Trap("non-html"),
            QUIET,
            Ex::https(
                get("/api/items", &[]),
                json(
                    &hardened_but(&["X-Frame-Options", "Content-Security-Policy"], &[]),
                    "{}",
                ),
            ),
        ),
        F::new(
            c,
            "trap_header_case",
            Case::Trap("header-case"),
            QUIET,
            page(&["x-frame-options: deny"]),
        ),
        // ALLOW-FROM is obsolete: browsers ignore it.
        F::new(
            c,
            "var_allow_from",
            Case::Variant("allow-from"),
            FIRE,
            page(&[
                "X-Frame-Options: ALLOW-FROM https://partner.test",
                "Content-Security-Policy: default-src 'self'",
            ]),
        ),
    ]
}

/// `referrer-policy-missing` (TOML; info · certain).
pub fn referrer_policy_missing() -> Vec<F> {
    let c = "referrer-policy-missing";
    let page = |add: &[&'static str], body: &str| {
        Ex::https(
            get("/", &[]),
            html(&hardened_but(&["Referrer-Policy"], add), body),
        )
    };
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Certain),
            page(&[], PAGE),
        )
        .evidence(in_resp(HEAD)),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(get("/", &[]), html(HARDENED, PAGE)),
        ),
        F::new(
            c,
            "trap_meta_referrer",
            Case::Trap("meta-referrer"),
            QUIET,
            page(
                &[],
                "<!doctype html><html><head><meta name=\"referrer\" content=\"no-referrer\">\
                 <title>Shop</title></head><body>hi</body></html>",
            ),
        ),
        F::new(
            c,
            "trap_non_html",
            Case::Trap("non-html"),
            QUIET,
            Ex::https(
                get("/api/items", &[]),
                json(&hardened_but(&["Referrer-Policy"], &[]), "{}"),
            ),
        ),
        // Fires as weak.
        F::new(
            c,
            "var_unsafe_url",
            Case::Variant("unsafe-url"),
            FIRE,
            page(&["Referrer-Policy: unsafe-url"], PAGE),
        ),
    ]
}

/// `content-sniffing-allowed` (TOML; info · certain; SR5 record
/// `docs/design/scanner/checks/content-sniffing-allowed.md`: a response whose
/// content a browser could interpret as active content — HTML, JSON, plain
/// text — without `X-Content-Type-Options: nosniff`).
pub fn content_sniffing_allowed() -> Vec<F> {
    let c = "content-sniffing-allowed";
    let no_nosniff =
        |add: &[&'static str]| html(&hardened_but(&["X-Content-Type-Options"], add), PAGE);
    // A cookie value that must never reach the issue (the redaction case).
    let secret = session_value(77);
    let mut cookie_lines: Vec<String> = hardened_but(&["X-Content-Type-Options"], &[])
        .iter()
        .map(|h| h.to_string())
        .collect();
    cookie_lines.push(format!(
        "Set-Cookie: session={secret}; Secure; HttpOnly; SameSite=Lax; Path=/"
    ));
    let cookie_refs: Vec<&str> = cookie_lines.iter().map(String::as_str).collect();
    vec![
        // Matched: an HTML page without the header.
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Certain),
            Ex::https(get("/", &[]), no_nosniff(&[])),
        )
        .evidence(in_resp(HEAD)),
        // Not matched: the header present with `nosniff`.
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(get("/", &[]), html(HARDENED, PAGE)),
        ),
        // Odd casing of the name and the value is still `nosniff`.
        F::new(
            c,
            "trap_header_case",
            Case::Trap("header-case"),
            QUIET,
            Ex::https(
                get("/", &[]),
                no_nosniff(&["x-content-type-options: NoSniff"]),
            ),
        ),
        // Duplicate lines, both `nosniff`: present (quiet, no panic; the
        // engine reads each line separately).
        F::new(
            c,
            "trap_duplicate_nosniff",
            Case::Trap("duplicate"),
            QUIET,
            Ex::https(
                get("/", &[]),
                no_nosniff(&[
                    "X-Content-Type-Options: nosniff",
                    "X-Content-Type-Options: nosniff",
                ]),
            ),
        ),
        // The same duplicates combined onto one line (RFC 9110 field
        // combining, what a server or intermediary sends on the wire):
        // still nosniff, so quiet.
        F::new(
            c,
            "trap_duplicate_joined",
            Case::Trap("duplicate-joined"),
            QUIET,
            Ex::https(
                get("/", &[]),
                no_nosniff(&["X-Content-Type-Options: nosniff, nosniff"]),
            ),
        ),
        // A content type that is not active content is not this check's business.
        F::new(
            c,
            "trap_non_active_type",
            Case::Trap("non-active-type"),
            QUIET,
            Ex::https(
                get("/img/logo.png", &[]),
                resp(
                    200,
                    &hardened_but(&["X-Content-Type-Options"], &["Content-Type: image/png"]),
                    "PNG",
                ),
            ),
        ),
        // No content type at all: unknown, so inconclusive (quiet).
        F::new(
            c,
            "trap_no_content_type",
            Case::Trap("no-content-type"),
            QUIET,
            Ex::https(
                get("/", &[]),
                resp(200, &hardened_but(&["X-Content-Type-Options"], &[]), PAGE),
            ),
        ),
        // The head is cut before the content type can be known: inconclusive
        // (quiet), and the hostile-safe parser does not panic on it.
        F::new(
            c,
            "trap_truncated_head",
            Case::Trap("truncated-head"),
            QUIET,
            Ex::https(get("/", &[]), "HTTP/1.1 200 OK\r\nContent-Type: text/ht"),
        ),
        // An exchange with no observed response: incomplete, quiet.
        F::new(
            c,
            "trap_incomplete",
            Case::Trap("incomplete"),
            QUIET,
            Ex {
                scheme: Scheme::Https,
                host: HOST.to_owned(),
                request: get("/", &[]),
                response: None,
            },
        ),
        // JSON is active-content-capable: fires without the header.
        F::new(
            c,
            "var_json",
            Case::Variant("json"),
            FIRE,
            Ex::https(
                get("/api/items", &[]),
                json(
                    &hardened_but(&["X-Content-Type-Options"], &[]),
                    "{\"items\":[]}",
                ),
            ),
        ),
        // Plain text likewise.
        F::new(
            c,
            "var_plain_text",
            Case::Variant("plain-text"),
            FIRE,
            Ex::https(
                get("/notes.txt", &[]),
                resp(
                    200,
                    &hardened_but(&["X-Content-Type-Options"], &["Content-Type: text/plain"]),
                    "hello",
                ),
            ),
        ),
        // Present but empty: no protection, fires.
        F::new(
            c,
            "var_empty_value",
            Case::Variant("empty-value"),
            FIRE,
            Ex::https(get("/", &[]), no_nosniff(&["X-Content-Type-Options:"])),
        ),
        // Present with another value: not `nosniff`, fires.
        F::new(
            c,
            "var_wrong_value",
            Case::Variant("wrong-value"),
            FIRE,
            Ex::https(
                get("/", &[]),
                no_nosniff(&["X-Content-Type-Options: sniff"]),
            ),
        ),
        // A malformed line (no colon) is not the header: fires, no panic.
        F::new(
            c,
            "var_malformed_header",
            Case::Variant("malformed-header"),
            FIRE,
            Ex::https(
                get("/", &[]),
                no_nosniff(&["X-Content-Type-Options nosniff"]),
            ),
        ),
        // The header name in body prose is not the header: still fires.
        F::new(
            c,
            "var_name_in_body",
            Case::Variant("name-in-body"),
            FIRE,
            Ex::https(
                get("/", &[]),
                html(
                    &hardened_but(&["X-Content-Type-Options"], &[]),
                    "<pre>X-Content-Type-Options: nosniff</pre>",
                ),
            ),
        ),
        // Redaction: the cookie value on the same response is never recorded.
        F::new(
            c,
            "var_redacted_cookie",
            Case::Variant("redacted-cookie"),
            FIRE,
            Ex::https(get("/login", &[]), html(&cookie_refs, PAGE)),
        )
        .masked(secret),
    ]
}

/// `permissions-policy-missing` (TOML; info · certain; SR5 record
/// `docs/design/scanner/checks/permissions-policy-missing.md`: an HTML
/// response with no `Permissions-Policy` header at all — presence of any
/// policy quiets it, so duplicates and odd casing are harmless here).
pub fn permissions_policy_missing() -> Vec<F> {
    let c = "permissions-policy-missing";
    let page = |add: &[&'static str]| Ex::https(get("/", &[]), html(&hardened_but(&[], add), PAGE));
    vec![
        // Matched: an HTML page with no Permissions-Policy header.
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Certain),
            page(&[]),
        )
        .evidence(in_resp(HEAD)),
        // Not matched: the header present with a policy.
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            page(&["Permissions-Policy: camera=(), microphone=(), geolocation=()"]),
        ),
        // Odd casing of the name is still the header.
        F::new(
            c,
            "trap_header_case",
            Case::Trap("header-case"),
            QUIET,
            page(&["permissions-policy: camera=()"]),
        ),
        // A content type that is not HTML is inconclusive (quiet).
        F::new(
            c,
            "trap_non_html",
            Case::Trap("non-html"),
            QUIET,
            Ex::https(
                get("/api/items", &[]),
                json(&hardened_but(&[], &[]), "{\"items\":[]}"),
            ),
        ),
        // No content type at all: unknown, quiet.
        F::new(
            c,
            "trap_no_content_type",
            Case::Trap("no-content-type"),
            QUIET,
            Ex::https(get("/", &[]), resp(200, &hardened_but(&[], &[]), PAGE)),
        ),
        // The head is cut before the content type can be known: quiet.
        F::new(
            c,
            "trap_truncated_head",
            Case::Trap("truncated-head"),
            QUIET,
            Ex::https(get("/", &[]), "HTTP/1.1 200 OK\r\nContent-Type: text/ht"),
        ),
        // No observed response: incomplete, quiet.
        F::new(
            c,
            "trap_incomplete",
            Case::Trap("incomplete"),
            QUIET,
            Ex {
                scheme: Scheme::Https,
                host: HOST.to_owned(),
                request: get("/", &[]),
                response: None,
            },
        ),
        // Present but empty: the record quiets any present header.
        F::new(
            c,
            "var_empty_value",
            Case::Variant("empty-value"),
            QUIET,
            page(&["Permissions-Policy:"]),
        ),
        // Duplicate lines: present, quiet (presence semantics).
        F::new(
            c,
            "var_duplicate",
            Case::Variant("duplicate"),
            QUIET,
            page(&[
                "Permissions-Policy: camera=()",
                "Permissions-Policy: microphone=()",
            ]),
        ),
    ]
}

/// `http-no-https-redirect` (native; low · firm).
pub fn http_no_https_redirect() -> Vec<F> {
    let c = "http-no-https-redirect";
    let seen_https = || Ex::https(get("/", &[]), html(HARDENED, PAGE));
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Low, Band::Firm),
            Ex::http(get("/login", &[]), html(&[], PAGE)),
        )
        .prior(seen_https())
        .evidence(in_req("GET /login HTTP/1.1")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::http(
                get("/login", &[]),
                resp(301, &["Location: https://shop.test/login"], ""),
            ),
        )
        .prior(seen_https()),
        F::new(
            c,
            "trap_never_https",
            Case::Trap("never-https"),
            QUIET,
            Ex::http(get("/login", &[]), html(&[], PAGE)),
        ),
        F::new(
            c,
            "trap_308_to_https",
            Case::Trap("308-to-https"),
            QUIET,
            Ex::http(
                get("/login", &[]),
                resp(308, &["Location: https://shop.test/login"], ""),
            ),
        )
        .prior(seen_https()),
        // Plan §17.4: any 3xx to `https://` on the same host is quiet.
        F::new(
            c,
            "trap_302_to_https",
            Case::Trap("302-to-https"),
            QUIET,
            Ex::http(
                get("/login", &[]),
                resp(302, &["Location: https://shop.test/login"], ""),
            ),
        )
        .prior(seen_https()),
        F::new(
            c,
            "trap_307_to_https",
            Case::Trap("307-to-https"),
            QUIET,
            Ex::http(
                get("/login", &[]),
                resp(307, &["Location: https://shop.test/login"], ""),
            ),
        )
        .prior(seen_https()),
        // Plan §17.4: a redirect to https on another host is not an upgrade.
        F::new(
            c,
            "var_redirect_https_other_host",
            Case::Variant("https-other-host"),
            FIRE,
            Ex::http(
                get("/login", &[]),
                resp(302, &["Location: https://login.other.test/"], ""),
            ),
        )
        .prior(seen_https()),
        // A temporary redirect that stays on http.
        F::new(
            c,
            "var_302_to_http",
            Case::Variant("302"),
            FIRE,
            Ex::http(
                get("/login", &[]),
                resp(302, &["Location: http://shop.test/home"], ""),
            ),
        )
        .prior(seen_https()),
        F::new(
            c,
            "var_hsts_preloaded",
            Case::Variant("hsts-preloaded"),
            FIRE,
            Ex::http(get("/login", &[]), html(&[], PAGE)),
        )
        .prior(Ex::https(
            get("/", &[]),
            html(
                &hardened_but(
                    &["Strict-Transport-Security"],
                    &["Strict-Transport-Security: max-age=63072000; includeSubDomains; preload"],
                ),
                PAGE,
            ),
        )),
    ]
}

/// `version-banner` (TOML; info · certain; key host + header).
pub fn version_banner() -> Vec<F> {
    let c = "version-banner";
    let with = |h: &'static str| Ex::https(get("/", &[]), html(&hardened_but(&[], &[h]), PAGE));
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Certain),
            with("Server: Apache/2.4.57 (Unix)"),
        )
        .evidence(in_resp("Apache/2.4.57")),
        F::new(c, "twin", Case::Twin, QUIET, with("Server: Apache")),
        F::new(
            c,
            "trap_product_only",
            Case::Trap("product-only"),
            QUIET,
            with("X-Powered-By: Express"),
        ),
        F::new(
            c,
            "var_via",
            Case::Variant("via"),
            FIRE,
            with("Via: 1.1 squid/5.7"),
        ),
        F::new(
            c,
            "var_powered_by",
            Case::Variant("x-powered-by"),
            FIRE,
            with("X-Powered-By: PHP/8.2.10"),
        ),
        F::new(
            c,
            "var_aspnet_version",
            Case::Variant("x-aspnet-version"),
            FIRE,
            with("X-AspNet-Version: 4.0.30319"),
        ),
        F::new(
            c,
            "var_header_case",
            Case::Variant("header-case"),
            FIRE,
            with("server: nginx/1.25.3"),
        ),
    ]
}

/// `broad-allow` (TOML; info · tentative).
pub fn broad_allow() -> Vec<F> {
    let c = "broad-allow";
    let opts = |path: &str, h: &'static str| {
        Ex::https(
            format!("OPTIONS {path} HTTP/1.1\r\nHost: shop.test\r\n\r\n"),
            resp(200, &[h], ""),
        )
    };
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Tentative),
            opts(
                "/files/report.html",
                "Allow: GET, HEAD, PUT, DELETE, OPTIONS",
            ),
        )
        .evidence(in_resp("PUT")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            opts("/files/report.html", "Allow: GET, HEAD, OPTIONS"),
        ),
        F::new(
            c,
            "trap_api_path",
            Case::Trap("api-path"),
            QUIET,
            opts("/api/v1/items/7", "Allow: GET, PUT, DELETE"),
        ),
        F::new(
            c,
            "var_lowercase",
            Case::Variant("lowercase"),
            FIRE,
            opts("/files/report.html", "Allow: get, head, put"),
        ),
        F::new(
            c,
            "var_trace",
            Case::Variant("trace"),
            FIRE,
            opts("/files/report.html", "Allow: GET, HEAD, TRACE"),
        ),
        F::new(
            c,
            "var_cors_methods",
            Case::Variant("cors-methods"),
            FIRE,
            opts(
                "/files/report.html",
                "Access-Control-Allow-Methods: GET, DELETE",
            ),
        ),
    ]
}

/// Every header-hygiene fixture.
pub fn all() -> Vec<F> {
    let mut v = Vec::new();
    v.extend(hsts_missing());
    v.extend(hsts_weak());
    v.extend(csp_missing());
    v.extend(csp_weak());
    v.extend(framing_missing());
    v.extend(referrer_policy_missing());
    v.extend(content_sniffing_allowed());
    v.extend(permissions_policy_missing());
    v.extend(http_no_https_redirect());
    v.extend(version_banner());
    v.extend(broad_allow());
    v
}

crate::passive_tests!(hsts_missing_tests, "hsts-missing";
    tp, twin, trap_plain_http, trap_header_case, var_max_age_zero,
    adv_var_name_in_other_value, adv_var_name_in_body, adv_trap_duplicate_hsts);
crate::passive_tests!(hsts_weak_tests, "hsts-weak";
    tp, twin, trap_max_age_zero, trap_http_scheme, trap_malformed,
    trap_unparseable_max_age, trap_header_case, trap_quoted_max_age,
    var_no_include_subdomains, var_short_with_include, var_duplicate_first_weak,
    trap_duplicate_first_strong, var_comma_joined, trap_incomplete, trap_truncated_head);
crate::passive_tests!(csp_missing_tests, "csp-missing";
    tp, twin, trap_non_html, trap_meta_csp, trap_header_case, var_report_only,
    adv_var_name_in_other_value);
crate::passive_tests!(csp_weak_tests, "csp-weak";
    tp, twin, trap_unsafe_inline_with_nonce, trap_star_in_img_src, var_split_headers,
    var_data_scheme, var_star_script, var_http_scheme,
    adv_trap_unsafe_inline_style_only, adv_trap_weak_report_only);
crate::passive_tests!(framing_missing_tests, "framing-missing";
    tp, twin, trap_frame_ancestors, trap_non_html, trap_header_case, var_allow_from);
crate::passive_tests!(referrer_policy_missing_tests, "referrer-policy-missing";
    tp, twin, trap_meta_referrer, trap_non_html, var_unsafe_url);
crate::passive_tests!(content_sniffing_allowed_tests, "content-sniffing-allowed";
    tp, twin, trap_header_case, trap_duplicate_nosniff, trap_duplicate_joined,
    trap_non_active_type,
    trap_no_content_type, trap_truncated_head, trap_incomplete, var_json,
    var_plain_text, var_empty_value, var_wrong_value, var_malformed_header,
    var_name_in_body, var_redacted_cookie);
crate::passive_tests!(permissions_policy_missing_tests, "permissions-policy-missing";
    tp, twin, trap_header_case, trap_non_html, trap_no_content_type, trap_truncated_head,
    trap_incomplete, var_empty_value, var_duplicate);
crate::passive_tests!(http_no_https_redirect_tests, "http-no-https-redirect";
    tp, twin, trap_never_https, trap_308_to_https, trap_302_to_https, trap_307_to_https,
    var_redirect_https_other_host, var_302_to_http, var_hsts_preloaded);
crate::passive_tests!(version_banner_tests, "version-banner";
    tp, twin, trap_product_only, var_via, var_powered_by, var_aspnet_version, var_header_case,
    adv_var_shopd, adv_trap_version_in_body, adv_trap_unrelated_header, adv_var_many_headers);
crate::passive_tests!(broad_allow_tests, "broad-allow";
    tp, twin, trap_api_path, var_lowercase, var_trace, var_cors_methods);
