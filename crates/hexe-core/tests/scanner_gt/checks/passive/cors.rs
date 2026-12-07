//! CORS (plan §5): `cors-reflected-origin`, `cors-null-origin`,
//! `cors-wildcard-credentials`.

use hexe_core::findings::Severity;

use crate::fixture::{get, grade, Band, Case, Expect};
use crate::passive::{in_req, in_resp, json, resp, Ex, PassiveFixture as F};

fn fire(s: Severity, b: Band) -> Expect {
    Expect::Fire(Some(grade(s, b)))
}

const FIRE: Expect = Expect::Fire(None);
const QUIET: Expect = Expect::Quiet;

const OTHER: &str = "https://other-site.test";
const BODY: &str = "{\"user\":\"alice\"}";

/// `GET /api/me` with `Origin: origin`, answered with `headers`.
fn api(origin: &str, headers: &[&str]) -> Ex {
    Ex::https(
        get("/api/me", &[&format!("Origin: {origin}")]),
        json(headers, BODY),
    )
}

/// `cors-reflected-origin` (native; medium; key host + path template).
/// Graded `Band::Lead` (≤ 0.6, plan §19): every fixture is one exchange
/// with one origin, and one reflected origin does not show that *any*
/// origin is reflected; only two different reflected origins may grade
/// higher.
pub fn cors_reflected_origin() -> Vec<F> {
    let c = "cors-reflected-origin";
    let acao = |o: &str| format!("Access-Control-Allow-Origin: {o}");
    let creds = "Access-Control-Allow-Credentials: true";
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Medium, Band::Lead),
            api(OTHER, &[&acao(OTHER), creds]),
        )
        .evidence(in_resp(acao(OTHER)))
        .evidence(in_resp(creds))
        .evidence(in_req(format!("Origin: {OTHER}"))),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            api(OTHER, &[&acao("https://shop.test"), creds]),
        ),
        F::new(
            c,
            "trap_trusted_origin",
            Case::Trap("trusted-origin"),
            QUIET,
            api(
                "https://partner.test",
                &[&acao("https://partner.test"), creds],
            ),
        )
        .trusted("https://partner.test"),
        F::new(
            c,
            "trap_no_credentials",
            Case::Trap("no-credentials"),
            QUIET,
            api(OTHER, &[&acao(OTHER)]),
        ),
        F::new(
            c,
            "trap_same_site",
            Case::Trap("same-site"),
            QUIET,
            api(
                "https://app.shop.test",
                &[&acao("https://app.shop.test"), creds],
            ),
        ),
        F::new(
            c,
            "var_preflight",
            Case::Variant("preflight"),
            FIRE,
            Ex::https(
                format!(
                    "OPTIONS /api/me HTTP/1.1\r\nHost: shop.test\r\nOrigin: {OTHER}\r\n\
                     Access-Control-Request-Method: PUT\r\n\r\n"
                ),
                resp(
                    204,
                    &[
                        &acao(OTHER),
                        creds,
                        "Access-Control-Allow-Methods: GET, PUT",
                    ],
                    "",
                ),
            ),
        ),
        F::new(
            c,
            "var_vary_origin",
            Case::Variant("vary-origin"),
            FIRE,
            api(OTHER, &[&acao(OTHER), creds, "Vary: Origin"]),
        ),
        F::new(
            c,
            "var_header_case",
            Case::Variant("header-case"),
            FIRE,
            api(
                OTHER,
                &[
                    &format!("access-control-allow-origin: {OTHER}"),
                    "access-control-allow-credentials: true",
                ],
            ),
        ),
    ]
}

/// `cors-null-origin` (native; medium · firm).
pub fn cors_null_origin() -> Vec<F> {
    let c = "cors-null-origin";
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Medium, Band::Firm),
            api(
                "null",
                &[
                    "Access-Control-Allow-Origin: null",
                    "Access-Control-Allow-Credentials: true",
                ],
            ),
        )
        .evidence(in_resp("Access-Control-Allow-Origin: null")),
        F::new(c, "twin", Case::Twin, QUIET, api("null", &[])),
        F::new(
            c,
            "trap_no_credentials",
            Case::Trap("no-credentials"),
            QUIET,
            api("null", &["Access-Control-Allow-Origin: null"]),
        ),
        F::new(
            c,
            "var_header_case",
            Case::Variant("header-case"),
            FIRE,
            api(
                "null",
                &[
                    "access-control-allow-origin: null",
                    "access-control-allow-credentials: true",
                ],
            ),
        ),
    ]
}

/// `cors-wildcard-credentials` (native; info · certain).
pub fn cors_wildcard_credentials() -> Vec<F> {
    let c = "cors-wildcard-credentials";
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Certain),
            api(
                OTHER,
                &[
                    "Access-Control-Allow-Origin: *",
                    "Access-Control-Allow-Credentials: true",
                ],
            ),
        )
        .evidence(in_resp("Access-Control-Allow-Origin: *")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            api(OTHER, &["Access-Control-Allow-Origin: *"]),
        ),
        F::new(
            c,
            "trap_credentials_false",
            Case::Trap("credentials-false"),
            QUIET,
            api(
                OTHER,
                &[
                    "Access-Control-Allow-Origin: *",
                    "Access-Control-Allow-Credentials: false",
                ],
            ),
        ),
        F::new(
            c,
            "var_header_case",
            Case::Variant("header-case"),
            FIRE,
            api(
                OTHER,
                &[
                    "access-control-allow-origin: *",
                    "ACCESS-CONTROL-ALLOW-CREDENTIALS: true",
                ],
            ),
        ),
    ]
}

/// Every CORS fixture.
pub fn all() -> Vec<F> {
    let mut v = Vec::new();
    v.extend(cors_reflected_origin());
    v.extend(cors_null_origin());
    v.extend(cors_wildcard_credentials());
    v
}

crate::passive_tests!(cors_reflected_origin_tests, "cors-reflected-origin";
    tp, twin, trap_trusted_origin, trap_no_credentials, trap_same_site, var_preflight,
    var_vary_origin, var_header_case,
    adv_var_suffix_lookalike, adv_var_prefix_lookalike, adv_trap_fixed_acao_no_origin,
    adv_trap_credentials_false);
crate::passive_tests!(cors_null_origin_tests, "cors-null-origin";
    tp, twin, trap_no_credentials, var_header_case);
crate::passive_tests!(cors_wildcard_credentials_tests, "cors-wildcard-credentials";
    tp, twin, trap_credentials_false, var_header_case,
    adv_var_vary_origin);
