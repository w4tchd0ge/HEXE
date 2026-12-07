//! Response-header hygiene (plan §5): `hsts-missing`, `csp-missing`,
//! `csp-weak`, `framing-missing`, `referrer-policy-missing`,
//! `http-no-https-redirect`, `version-banner`, `broad-allow`.

use hexe_core::findings::Severity;

use crate::fixture::{get, grade, Band, Case, Expect};
use crate::passive::{
    hardened_but, html, in_req, in_resp, json, resp, Ex, PassiveFixture as F, HARDENED, PAGE,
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
    v.extend(csp_missing());
    v.extend(csp_weak());
    v.extend(framing_missing());
    v.extend(referrer_policy_missing());
    v.extend(http_no_https_redirect());
    v.extend(version_banner());
    v.extend(broad_allow());
    v
}

crate::passive_tests!(hsts_missing_tests, "hsts-missing";
    tp, twin, trap_plain_http, trap_header_case, var_max_age_zero,
    adv_var_name_in_other_value, adv_var_name_in_body, adv_trap_duplicate_hsts);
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
crate::passive_tests!(http_no_https_redirect_tests, "http-no-https-redirect";
    tp, twin, trap_never_https, trap_308_to_https, trap_302_to_https, trap_307_to_https,
    var_redirect_https_other_host, var_302_to_http, var_hsts_preloaded);
crate::passive_tests!(version_banner_tests, "version-banner";
    tp, twin, trap_product_only, var_via, var_powered_by, var_aspnet_version, var_header_case,
    adv_var_shopd, adv_trap_version_in_body, adv_trap_unrelated_header, adv_var_many_headers);
crate::passive_tests!(broad_allow_tests, "broad-allow";
    tp, twin, trap_api_path, var_lowercase, var_trace, var_cors_methods);
