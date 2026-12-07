//! Adversarial SC2 passive cases written by QA in Phase 4, before reading
//! the passive check code (expectations come from plan §5 and the RFCs, not
//! from the implementation). Every slug starts with `adv_` and is listed in
//! its check's `passive_tests!` block, so it runs, is scored and is covered
//! by `catalogue_matches_the_tests` like any other fixture.
//!
//! FP traps: a header name spelled inside another header's value or the
//! body; a weak policy only in `-Report-Only` beside an enforced strict one;
//! `unsafe-inline` in `style-src` only; flags spelled inside a cookie value
//! or path; a comma inside `Expires`; look-alike private addresses
//! (`110.0.0.15`, `172.32.x`); the proxy chain's own `X-Forwarded-For` in the
//! request; key names that only start like a secret name; base64-broken or
//! dot-less "JWTs"; `public, no-store`.
//! FN variants: a look-alike origin (`evilshop.test`, `shop.test.evil…`);
//! a session cookie whose flags are only in its value; a chunked body that
//! splits the evidence; a huge JWT in a body; 2,000 headers before the
//! banner; `Server: shopd/2.4` (the demo shop's banner).

use hexe_core::findings::Severity;

use crate::fixture::{get, grade, Band, Case, Expect};
use crate::passive::{
    fake, fake_access_key_id, fake_pem, hardened_but, html, in_resp, json, jwt, resp,
    session_value, Ex, PassiveFixture as F, ALNUM, HARDENED, PAGE,
};

const FIRE: Expect = Expect::Fire(None);
const QUIET: Expect = Expect::Quiet;

fn fire(s: Severity, b: Band) -> Expect {
    Expect::Fire(Some(grade(s, b)))
}

/// A raw chunked 200 response of `ctype` whose body is `chunks`.
fn chunked(ctype: &str, extra: &[&str], chunks: &[&str]) -> String {
    let mut s = format!("HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\n");
    for h in extra {
        s.push_str(h);
        s.push_str("\r\n");
    }
    s.push_str("Transfer-Encoding: chunked\r\n\r\n");
    for c in chunks {
        s.push_str(&format!("{:x}\r\n{c}\r\n", c.len()));
    }
    s.push_str("0\r\n\r\n");
    s
}

/// An HTML page with `HARDENED` headers plus `extra` Set-Cookie values.
fn sets(cookies: &[String]) -> String {
    let lines: Vec<String> = cookies.iter().map(|c| format!("Set-Cookie: {c}")).collect();
    let mut h: Vec<&str> = HARDENED.to_vec();
    h.extend(lines.iter().map(String::as_str));
    html(&h, PAGE)
}

/// `GET /api/me` with `Origin: origin`, answered with `headers`.
fn api(origin: &str, headers: &[&str]) -> Ex {
    Ex::https(
        get("/api/me", &[&format!("Origin: {origin}")]),
        json(headers, "{\"user\":\"alice\"}"),
    )
}

const IAT: u64 = 1_767_225_600; // 2026-01-01

fn hs256(payload: &str) -> String {
    jwt("{\"alg\":\"HS256\",\"typ\":\"JWT\"}", payload)
}

/// Every adversarial passive fixture.
pub fn all() -> Vec<F> {
    let mut v = Vec::new();
    v.extend(headers());
    v.extend(cookies());
    v.extend(cors());
    v.extend(disclosure());
    v.extend(secrets());
    v
}

fn headers() -> Vec<F> {
    let no_hsts = |extra: &[&'static str]| {
        Ex::https(
            get("/", &[]),
            html(&hardened_but(&["Strict-Transport-Security"], extra), PAGE),
        )
    };
    let many: Vec<String> = (0..2_000).map(|i| format!("X-Pad-{i}: v")).collect();
    let mut many_refs: Vec<&str> = many.iter().map(String::as_str).collect();
    many_refs.extend_from_slice(HARDENED);
    many_refs.push("Server: nginx/1.25.3");
    let many_page = html(&many_refs, PAGE);
    vec![
        // The header name inside another header's value is not the header.
        F::new(
            "hsts-missing",
            "adv_var_name_in_other_value",
            Case::Variant("name-in-other-value"),
            FIRE,
            no_hsts(&["X-Note: Strict-Transport-Security: max-age=31536000"]),
        ),
        // ... nor is the name in the body.
        F::new(
            "hsts-missing",
            "adv_var_name_in_body",
            Case::Variant("name-in-body"),
            FIRE,
            Ex::https(
                get("/", &[]),
                html(
                    &hardened_but(&["Strict-Transport-Security"], &[]),
                    "<pre>Strict-Transport-Security: max-age=31536000</pre>",
                ),
            ),
        ),
        // Two HSTS headers, both valid: present (no issue, no panic).
        F::new(
            "hsts-missing",
            "adv_trap_duplicate_hsts",
            Case::Trap("duplicate"),
            QUIET,
            no_hsts(&[
                "Strict-Transport-Security: max-age=31536000",
                "Strict-Transport-Security: max-age=31536000; includeSubDomains",
            ]),
        ),
        F::new(
            "csp-missing",
            "adv_var_name_in_other_value",
            Case::Variant("name-in-other-value"),
            FIRE,
            Ex::https(
                get("/", &[]),
                html(
                    &hardened_but(
                        &["Content-Security-Policy"],
                        &["X-Info: Content-Security-Policy: default-src 'self'"],
                    ),
                    PAGE,
                ),
            ),
        ),
        // `unsafe-inline` in style-src only (plan: script-src/default-src).
        F::new(
            "csp-weak",
            "adv_trap_unsafe_inline_style_only",
            Case::Trap("style-src"),
            QUIET,
            Ex::https(
                get("/", &[]),
                html(
                    &hardened_but(
                        &["Content-Security-Policy"],
                        &["Content-Security-Policy: default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'"],
                    ),
                    PAGE,
                ),
            ),
        ),
        // A weak policy that is only reported, beside an enforced strict one.
        F::new(
            "csp-weak",
            "adv_trap_weak_report_only",
            Case::Trap("report-only"),
            QUIET,
            Ex::https(
                get("/", &[]),
                html(
                    &hardened_but(
                        &[],
                        &["Content-Security-Policy-Report-Only: script-src * 'unsafe-inline'"],
                    ),
                    PAGE,
                ),
            ),
        ),
        // The demo shop's banner (plan §16.2).
        F::new(
            "version-banner",
            "adv_var_shopd",
            Case::Variant("shopd"),
            fire(Severity::Info, Band::Certain),
            Ex::https(get("/", &[]), html(&hardened_but(&[], &["Server: shopd/2.4"]), PAGE)),
        )
        .evidence(in_resp("shopd/2.4")),
        // A version only in the body, the header has the bare product.
        F::new(
            "version-banner",
            "adv_trap_version_in_body",
            Case::Trap("body"),
            QUIET,
            Ex::https(
                get("/", &[]),
                html(
                    &hardened_but(&[], &["Server: nginx"]),
                    "<p>Server: nginx/1.25.3</p>",
                ),
            ),
        ),
        // A version-shaped value in a header that is not a banner.
        F::new(
            "version-banner",
            "adv_trap_unrelated_header",
            Case::Trap("unrelated-header"),
            QUIET,
            Ex::https(
                get("/", &[]),
                html(
                    &hardened_but(&[], &["X-App-Build: web/2.4.57", "ETag: \"1.2.3\""]),
                    PAGE,
                ),
            ),
        ),
        // 2,000 headers before the banner (~30 KiB head, inside the cap).
        F::new(
            "version-banner",
            "adv_var_many_headers",
            Case::Variant("many-headers"),
            FIRE,
            Ex::https(get("/", &[]), many_page),
        )
        .evidence(in_resp("nginx/1.25.3")),
    ]
}

fn cookies() -> Vec<F> {
    let sid = session_value(91);
    let on = |cookies: Vec<String>| Ex::https(get("/login", &[]), sets(&cookies));
    vec![
        // The flag words only inside the value and the path: no flags.
        F::new(
            "cookie-flags",
            "adv_var_flags_in_value",
            Case::Variant("flags-in-value"),
            FIRE,
            on(vec![format!("sessionid={sid}HttpOnlySecure; Path=/SameSite=Lax")]),
        )
        .evidence(in_resp("sessionid=")),
        // A comma inside `Expires` must not cut the attributes after it.
        F::new(
            "cookie-flags",
            "adv_trap_expires_comma",
            Case::Trap("expires-comma"),
            QUIET,
            on(vec![format!(
                "sessionid={sid}; Expires=Wed, 21 Oct 2026 07:28:00 GMT; Path=/; Secure; HttpOnly; SameSite=Lax"
            )]),
        ),
        // Two complete cookies, then a third incomplete session cookie.
        F::new(
            "cookie-flags",
            "adv_var_third_set_cookie",
            Case::Variant("third"),
            FIRE,
            on(vec![
                "lang=en; Path=/".to_owned(),
                format!("csrftoken={}; Path=/; Secure; SameSite=Lax", session_value(92)),
                format!("sessionid={sid}; Path=/; Secure"),
            ]),
        ),
        // Mutation sanity (QA Phase 4): only `Secure` missing, over HTTPS.
        F::new(
            "cookie-flags",
            "adv_var_only_secure_missing",
            Case::Variant("only-secure"),
            FIRE,
            on(vec![format!("sessionid={sid}; Path=/; HttpOnly; SameSite=Lax")]),
        ),
        F::new(
            "cookie-domain-broad",
            "adv_trap_domain_upper_case",
            Case::Trap("domain-case"),
            QUIET,
            on(vec![format!(
                "sessionid={sid}; Domain=SHOP.TEST; Path=/; Secure; HttpOnly; SameSite=Lax"
            )]),
        ),
        // A prefix-looking value is not a prefixed name.
        F::new(
            "cookie-prefix-violation",
            "adv_trap_prefix_in_value",
            Case::Trap("prefix-in-value"),
            QUIET,
            on(vec![format!(
                "sessionid=__Host-{sid}; Path=/; Secure; HttpOnly; SameSite=Lax"
            )]),
        ),
        F::new(
            "cacheable-sensitive",
            "adv_trap_public_no_store",
            Case::Trap("public-no-store"),
            QUIET,
            Ex::https(
                get("/account", &[]),
                html(
                    &[
                        "Cache-Control: public, no-store",
                        "Set-Cookie: sessionid=abc; Secure; HttpOnly; SameSite=Lax",
                    ],
                    PAGE,
                ),
            ),
        ),
    ]
}

fn cors() -> Vec<F> {
    let creds = "Access-Control-Allow-Credentials: true";
    let reflect = |origin: &str| {
        let acao = format!("Access-Control-Allow-Origin: {origin}");
        api(origin, &[acao.as_str(), creds, "Vary: Origin"])
    };
    vec![
        // `evilshop.test` is not a subdomain of `shop.test`.
        F::new(
            "cors-reflected-origin",
            "adv_var_suffix_lookalike",
            Case::Variant("suffix-lookalike"),
            FIRE,
            reflect("https://evilshop.test"),
        ),
        // `shop.test.evil.example` is not same-site either.
        F::new(
            "cors-reflected-origin",
            "adv_var_prefix_lookalike",
            Case::Variant("prefix-lookalike"),
            FIRE,
            reflect("https://shop.test.evil.example"),
        ),
        // Mutation sanity: credentials explicitly `false`.
        F::new(
            "cors-reflected-origin",
            "adv_trap_credentials_false",
            Case::Trap("credentials-false"),
            QUIET,
            api(
                "https://evilshop.test",
                &[
                    "Access-Control-Allow-Origin: https://evilshop.test",
                    "Access-Control-Allow-Credentials: false",
                ],
            ),
        ),
        // A fixed partner origin, the request had none: not a reflection.
        F::new(
            "cors-reflected-origin",
            "adv_trap_fixed_acao_no_origin",
            Case::Trap("fixed-acao"),
            QUIET,
            Ex::https(
                get("/api/me", &[]),
                json(
                    &[
                        "Access-Control-Allow-Origin: https://partner.example",
                        creds,
                    ],
                    "{}",
                ),
            ),
        ),
        // `Vary: Origin` does not make `*` with credentials safe.
        F::new(
            "cors-wildcard-credentials",
            "adv_var_vary_origin",
            Case::Variant("vary"),
            FIRE,
            api(
                "https://other-site.test",
                &["Access-Control-Allow-Origin: *", creds, "Vary: Origin"],
            ),
        ),
    ]
}

fn disclosure() -> Vec<F> {
    let page = |body: &str| Ex::https(get("/status", &[]), html(HARDENED, body));
    vec![
        // `110.0.0.15` contains `10.0.0.1` but is public.
        F::new(
            "internal-address-disclosure",
            "adv_trap_longer_number",
            Case::Trap("longer-number"),
            QUIET,
            page("<p>edge 110.0.0.15 answered</p>"),
        ),
        // 172.32.0.0 is outside 172.16.0.0/12.
        F::new(
            "internal-address-disclosure",
            "adv_trap_172_32",
            Case::Trap("172.32"),
            QUIET,
            page("<p>edge 172.32.0.1 answered</p>"),
        ),
        // ... and 172.31.255.1 is inside it.
        F::new(
            "internal-address-disclosure",
            "adv_var_172_31",
            Case::Variant("172.31"),
            FIRE,
            page("<p>upstream 172.31.255.1 answered</p>"),
        )
        .evidence(in_resp("172.31.255.1")),
        // The proxy chain's own header in the request is not a disclosure.
        F::new(
            "internal-address-disclosure",
            "adv_trap_request_x_forwarded_for",
            Case::Trap("request-xff"),
            QUIET,
            Ex::https(
                get(
                    "/status",
                    &["X-Forwarded-For: 10.9.8.7", "X-Real-IP: 192.168.1.20"],
                ),
                html(HARDENED, PAGE),
            ),
        ),
        // A SQL error split across two chunks.
        F::new(
            "error-text-in-traffic",
            "adv_var_chunk_split",
            Case::Variant("chunked"),
            FIRE,
            Ex::https(
                get("/report", &[]),
                chunked(
                    "text/html",
                    HARDENED,
                    &[
                        "<pre>You have an error in your SQL syn",
                        "tax; check the manual</pre>",
                    ],
                ),
            ),
        ),
    ]
}

fn secrets() -> Vec<F> {
    let pem = fake_pem(95);
    // Split inside the `PRIVATE KEY` marker itself.
    let cut = pem.find("PRIVATE").expect("marker") + 3;
    let (a, b) = pem.split_at(cut);
    let big_claims = format!(
        "{{\"iss\":\"shop\",\"sub\":\"hexe-user\",\"iat\":{IAT},\"blob\":\"{}\"}}",
        fake(96, 12_000, ALNUM)
    );
    let big = hs256(&big_claims);
    vec![
        // A PEM block split across two chunks.
        F::new(
            "secret-in-response",
            "adv_var_pem_chunk_split",
            Case::Variant("chunked"),
            FIRE,
            Ex::https(get("/api/debug", &[]), chunked("text/plain", &[], &[a, b])),
        ),
        // A large (~16 KB) but realistic JWT with no `exp`, in a JSON body.
        F::new(
            "jwt-weak-claims",
            "adv_var_huge_claims",
            Case::Variant("huge"),
            FIRE,
            Ex::https(
                get("/api/token", &[]),
                json(&[], &format!("{{\"access_token\":\"{big}\"}}")),
            ),
        ),
        // Mutation sanity: the plan's 30-day line, exactly and one day over.
        F::new(
            "jwt-weak-claims",
            "adv_trap_lifetime_exactly_30_days",
            Case::Trap("30-days"),
            QUIET,
            Ex::https(
                get("/api/token", &[]),
                json(
                    &[],
                    &format!(
                        "{{\"access_token\":\"{}\"}}",
                        hs256(&format!(
                            "{{\"iss\":\"shop\",\"iat\":{IAT},\"exp\":{}}}",
                            IAT + 30 * 86_400
                        ))
                    ),
                ),
            ),
        ),
        F::new(
            "jwt-weak-claims",
            "adv_var_lifetime_31_days",
            Case::Variant("31-days"),
            FIRE,
            Ex::https(
                get("/api/token", &[]),
                json(
                    &[],
                    &format!(
                        "{{\"access_token\":\"{}\"}}",
                        hs256(&format!(
                            "{{\"iss\":\"shop\",\"iat\":{IAT},\"exp\":{}}}",
                            IAT + 31 * 86_400
                        ))
                    ),
                ),
            ),
        ),
        // A real key near an unrelated `…SampleRate` setting (analytics
        // configs carry one): `sample` is not an example label here.
        F::new(
            "secret-in-response",
            "adv_var_sample_rate_nearby",
            Case::Variant("sample-rate"),
            FIRE,
            Ex::https(
                get("/api/config", &[]),
                json(
                    &[],
                    &format!(
                        "{{\"tracesSampleRate\":0.2,\"storage\":{{\"accessKeyId\":\"{}\"}}}}",
                        fake_access_key_id(97)
                    ),
                ),
            ),
        ),
        // QA-2613 re-test: the same config in snake_case (server-side
        // SDKs spell it `traces_sample_rate`); `_` glues `sample` into an
        // identifier as much as camelCase does.
        F::new(
            "secret-in-response",
            "adv_var_sample_rate_snake_case",
            Case::Variant("sample-rate-snake"),
            FIRE,
            Ex::https(
                get("/api/config", &[]),
                json(
                    &[],
                    &format!(
                        "{{\"traces_sample_rate\":0.2,\"storage\":{{\"access_key_id\":\"{}\"}}}}",
                        fake_access_key_id(98)
                    ),
                ),
            ),
        ),
        // QA-2613 re-test, one side at a time: `resample` (a letter glued
        // to the front) and `sampler` (a letter glued to the end) are not
        // the label word `sample`.
        F::new(
            "secret-in-response",
            "adv_var_resample_nearby",
            Case::Variant("resample"),
            FIRE,
            Ex::https(
                get("/api/config", &[]),
                json(
                    &[],
                    &format!(
                        "{{\"resample\":true,\"storage\":{{\"accessKeyId\":\"{}\"}}}}",
                        fake_access_key_id(99)
                    ),
                ),
            ),
        ),
        F::new(
            "secret-in-response",
            "adv_var_sampler_nearby",
            Case::Variant("sampler"),
            FIRE,
            Ex::https(
                get("/api/config", &[]),
                json(
                    &[],
                    &format!(
                        "{{\"sampler\":\"always_on\",\"storage\":{{\"accessKeyId\":\"{}\"}}}}",
                        fake_access_key_id(100)
                    ),
                ),
            ),
        ),
        // QA re-check of QA-2619 (aedb22fa): a field ends only at `,` `;`
        // `{` `[` or a line break, so in minified HTML or a query string
        // an unrelated `sample` before the key still reads as its label.
        F::new(
            "secret-in-response",
            "adv_var_sample_meta_tag",
            Case::Variant("sample-meta-tag"),
            FIRE,
            Ex::https(
                get("/", &[]),
                html(&[], &format!(
                    "<head><meta name=\"sample-rate\" content=\"0.2\"><meta name=\"aws-key\" content=\"{}\"></head>",
                    fake_access_key_id(101)
                )),
            ),
        ),
        F::new(
            "secret-in-response",
            "adv_var_sample_query_param",
            Case::Variant("sample-query"),
            FIRE,
            Ex::https(
                get("/", &[]),
                html(&[], &format!(
                    "<a href=\"/export?sample=1&amp;key={}\">export</a>",
                    fake_access_key_id(102)
                )),
            ),
        ),
        // QA-2620 re-check (558bacf0): a label word in a sibling table cell
        // of a minified page is not the key's label.
        F::new(
            "secret-in-response",
            "adv_var_sample_table_cell",
            Case::Variant("sample-table-cell"),
            FIRE,
            Ex::https(
                get("/", &[]),
                html(&[], &format!(
                    "<table><tr><td>sample</td><td>{}</td></tr></table>",
                    fake_access_key_id(103)
                )),
            ),
        ),
        // `eyJ…` segments that are not base64url JSON.
        F::new(
            "jwt-weak-claims",
            "adv_trap_bad_base64",
            Case::Trap("bad-base64"),
            QUIET,
            Ex::https(
                get("/api/token", &[]),
                json(
                    &[],
                    "{\"access_token\":\"eyJhbGciOi!!.eyJzdWIi$$.c2lnbmF0dXJl\"}",
                ),
            ),
        ),
        // One base64url JSON segment, no dots: not a JWT.
        F::new(
            "jwt-in-query",
            "adv_trap_no_dots",
            Case::Trap("no-dots"),
            QUIET,
            Ex::https(
                get("/cb?state=eyJhbGciOiJIUzI1NiJ9", &[]),
                html(HARDENED, PAGE),
            ),
        ),
        // `tokenizer` / `passwordless` start like secret names but are not.
        F::new(
            "credentials-in-url",
            "adv_trap_name_prefix",
            Case::Trap("name-prefix"),
            QUIET,
            Ex::https(
                get("/search?tokenizer=wordpiece&passwordless=enabled", &[]),
                html(HARDENED, PAGE),
            ),
        ),
        F::new(
            "password-in-get",
            "adv_trap_password_in_path",
            Case::Trap("path"),
            QUIET,
            Ex::https(
                get("/forgot-password?email=alice%40shop.test", &[]),
                html(HARDENED, PAGE),
            ),
        ),
        // `Authorization: Basic` as body text over HTTP, no header.
        F::new(
            "basic-auth-over-http",
            "adv_trap_in_body",
            Case::Trap("body"),
            QUIET,
            Ex::http(
                crate::fixture::with_body(
                    "POST",
                    "/notes",
                    "text/plain",
                    "Authorization: Basic aGV4ZTpwdw==",
                    &[],
                ),
                resp(204, &[], ""),
            ),
        ),
    ]
}
