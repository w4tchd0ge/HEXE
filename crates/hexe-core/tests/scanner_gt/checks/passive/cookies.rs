//! Cookies, caching and forms (plan §5): `cookie-flags`,
//! `cookie-domain-broad`, `cookie-prefix-violation`, `cookie-sent-over-http`
//! (SR5), `cacheable-sensitive`, `form-without-csrf-token`.

use hexe_core::findings::Severity;

use crate::fixture::{get, grade, Band, Case, Expect};
use crate::passive::{
    get_on, html, in_req, in_resp, resp, session_value, Ex, PassiveFixture as F, APP_HOST,
    HARDENED, PAGE,
};

fn fire(s: Severity, b: Band) -> Expect {
    Expect::Fire(Some(grade(s, b)))
}

const FIRE: Expect = Expect::Fire(None);
const QUIET: Expect = Expect::Quiet;

/// A hardened HTML page setting `cookies` (each a full `Set-Cookie` value).
fn sets(cookies: &[String]) -> String {
    let lines: Vec<String> = cookies.iter().map(|c| format!("Set-Cookie: {c}")).collect();
    let mut h: Vec<&str> = HARDENED.to_vec();
    h.extend(lines.iter().map(String::as_str));
    html(&h, PAGE)
}

/// `cookie-flags` (native; low · firm, tentative for non-session-like; key
/// host + cookie name).
pub fn cookie_flags() -> Vec<F> {
    let c = "cookie-flags";
    let sid = session_value(1);
    let on = |cookies: Vec<String>| Ex::https(get("/login", &[]), sets(&cookies));
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Low, Band::Firm),
            on(vec![format!("sessionid={sid}; Path=/")]),
        )
        .evidence(in_resp("sessionid=")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            on(vec![format!(
                "sessionid={sid}; Path=/; Secure; HttpOnly; SameSite=Lax"
            )]),
        ),
        F::new(
            c,
            "trap_deletion_max_age",
            Case::Trap("deletion"),
            QUIET,
            on(vec!["sessionid=; Max-Age=0; Path=/".to_owned()]),
        ),
        F::new(
            c,
            "trap_deletion_expires",
            Case::Trap("deletion-expires"),
            QUIET,
            on(vec![
                "sessionid=deleted; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Path=/".to_owned(),
            ]),
        ),
        F::new(
            c,
            "trap_preference",
            Case::Trap("preference"),
            QUIET,
            on(vec!["theme=dark; Path=/".to_owned()]),
        ),
        // Every flag present, in odd case and spacing: recognised.
        F::new(
            c,
            "trap_odd_case_complete",
            Case::Trap("odd-case-complete"),
            QUIET,
            on(vec![format!(
                "sessionid={sid} ;SECURE;  httponly ; samesite=STRICT"
            )]),
        ),
        // Odd case, SameSite missing.
        F::new(
            c,
            "var_odd_case",
            Case::Variant("odd-case"),
            FIRE,
            on(vec![format!("sessionid={sid};secure;HTTPONLY")]),
        ),
        F::new(
            c,
            "var_second_set_cookie",
            Case::Variant("second-set-cookie"),
            FIRE,
            on(vec![
                "theme=dark; Path=/; Secure; HttpOnly; SameSite=Lax".to_owned(),
                format!("sessionid={sid}; Path=/"),
            ]),
        )
        .evidence(in_resp(format!("sessionid={sid}"))),
        F::new(
            c,
            "var_samesite_none_without_secure",
            Case::Variant("samesite-none"),
            FIRE,
            on(vec![format!(
                "sessionid={sid}; Path=/; HttpOnly; SameSite=None"
            )]),
        ),
        // Not session-like by name, but a high-entropy value: tentative.
        F::new(
            c,
            "var_non_session_entropy",
            Case::Variant("non-session-entropy"),
            fire(Severity::Low, Band::Tentative),
            on(vec![format!("trk={}; Path=/", session_value(2))]),
        ),
    ]
}

/// `cookie-domain-broad` (native; info · firm).
pub fn cookie_domain_broad() -> Vec<F> {
    let c = "cookie-domain-broad";
    let sid = session_value(3);
    let on = |attrs: &str| {
        let cookie = format!("sid={sid}; Path=/; Secure; HttpOnly; SameSite=Lax{attrs}");
        Ex::https(get_on(APP_HOST, "/", &[]), sets(&[cookie])).at_host(APP_HOST)
    };
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Firm),
            on("; Domain=shop.test"),
        )
        .evidence(in_resp("Domain=shop.test")),
        F::new(c, "twin", Case::Twin, QUIET, on("; Domain=app.shop.test")),
        F::new(c, "trap_host_only", Case::Trap("host-only"), QUIET, on("")),
        F::new(
            c,
            "var_leading_dot",
            Case::Variant("leading-dot"),
            FIRE,
            on("; Domain=.shop.test"),
        ),
        F::new(
            c,
            "var_attr_case",
            Case::Variant("attr-case"),
            FIRE,
            on("; domain=SHOP.TEST"),
        ),
    ]
}

/// `cookie-prefix-violation` (native; low · certain).
pub fn cookie_prefix_violation() -> Vec<F> {
    let c = "cookie-prefix-violation";
    let sid = session_value(4);
    let on = |cookie: String| Ex::https(get("/", &[]), sets(&[cookie]));
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Low, Band::Certain),
            on(format!(
                "__Host-sid={sid}; Path=/; Secure; HttpOnly; Domain=shop.test"
            )),
        )
        .evidence(in_resp("__Host-sid")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            on(format!("__Host-sid={sid}; Path=/; Secure; HttpOnly")),
        ),
        F::new(
            c,
            "trap_secure_prefix_valid",
            Case::Trap("valid-secure-prefix"),
            QUIET,
            on("__Secure-pref=1; Path=/; Secure; Domain=shop.test".to_owned()),
        ),
        F::new(
            c,
            "var_host_path",
            Case::Variant("host-path"),
            FIRE,
            on(format!("__Host-sid={sid}; Path=/app; Secure")),
        ),
        F::new(
            c,
            "var_host_no_secure",
            Case::Variant("host-no-secure"),
            FIRE,
            on(format!("__Host-sid={sid}; Path=/")),
        ),
        F::new(
            c,
            "var_secure_no_secure",
            Case::Variant("secure-no-secure"),
            FIRE,
            on(format!("__Secure-id={sid}; Path=/")),
        ),
        F::new(
            c,
            "var_mixed_case",
            Case::Variant("mixed-case"),
            FIRE,
            on(format!("__HOST-sid={sid}; Path=/")),
        ),
    ]
}

/// `cacheable-sensitive` (native; low · firm; key host + path template).
pub fn cacheable_sensitive() -> Vec<F> {
    let c = "cacheable-sensitive";
    let sid = session_value(5);
    let cookie = format!("Cookie: sessionid={sid}");
    let account = |extra: &[&str]| {
        let mut h: Vec<&str> = HARDENED.to_vec();
        h.extend_from_slice(extra);
        html(&h, PAGE)
    };
    let set = format!("Set-Cookie: sessionid={sid}; Path=/; Secure; HttpOnly; SameSite=Lax");
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Low, Band::Firm),
            Ex::https(
                get("/account", &[&cookie]),
                account(&["Cache-Control: public, max-age=600"]),
            ),
        )
        .evidence(in_resp("public")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(
                get("/account", &[&cookie]),
                account(&["Cache-Control: private, max-age=600"]),
            ),
        ),
        F::new(
            c,
            "trap_no_store",
            Case::Trap("no-store"),
            QUIET,
            Ex::https(
                get("/home", &[]),
                account(&[&set, "Cache-Control: no-store"]),
            ),
        ),
        F::new(
            c,
            "trap_static_asset",
            Case::Trap("static-asset"),
            QUIET,
            Ex::https(
                get("/static/site.css", &[]),
                resp(
                    200,
                    &[
                        "Content-Type: text/css",
                        "Cache-Control: public, max-age=31536000, immutable",
                    ],
                    "body{margin:0}",
                ),
            ),
        ),
        F::new(
            c,
            "var_set_cookie_s_maxage",
            Case::Variant("s-maxage"),
            FIRE,
            Ex::https(
                get("/home", &[]),
                account(&[&set, "Cache-Control: s-maxage=300"]),
            ),
        ),
        F::new(
            c,
            "var_authorization",
            Case::Variant("authorization"),
            FIRE,
            Ex::https(
                get("/api/me", &["Authorization: Bearer hexeT0kenValue"]),
                account(&["Cache-Control: public, max-age=60"]),
            ),
        ),
        F::new(
            c,
            "var_expires_future",
            Case::Variant("expires-future"),
            FIRE,
            Ex::https(
                get("/home", &[]),
                account(&[&set, "Expires: Fri, 01 Jan 2100 00:00:00 GMT"]),
            ),
        ),
    ]
}

/// `form-without-csrf-token` (native; info · tentative).
pub fn form_without_csrf_token() -> Vec<F> {
    let c = "form-without-csrf-token";
    let page = |form: &str, extra: &[&str]| {
        let mut h: Vec<&str> = HARDENED.to_vec();
        h.extend_from_slice(extra);
        Ex::https(
            get("/profile", &[]),
            html(
                &h,
                &format!(
                    "<!doctype html><html><head><title>Profile</title></head><body>{form}</body></html>"
                ),
            ),
        )
    };
    let sid = session_value(6);
    let lax = format!("Set-Cookie: sessionid={sid}; Path=/; Secure; HttpOnly; SameSite=Lax");
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Tentative),
            page(
                "<form method=\"post\" action=\"/profile\"><input name=\"email\">\
                 <button>Save</button></form>",
                &[],
            ),
        )
        .evidence(in_resp("<form")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            page(
                "<form method=\"post\" action=\"/profile\"><input type=\"hidden\" \
                 name=\"csrf_token\" value=\"hexeCsrf0123456789\"><input name=\"email\">\
                 <button>Save</button></form>",
                &[],
            ),
        ),
        F::new(
            c,
            "trap_get_form",
            Case::Trap("get-form"),
            QUIET,
            page(
                "<form method=\"get\" action=\"/search\"><input name=\"q\"></form>",
                &[],
            ),
        ),
        F::new(
            c,
            "trap_token_other_name",
            Case::Trap("token-name"),
            QUIET,
            page(
                "<form method=\"post\" action=\"/profile\"><input type=\"hidden\" \
                 name=\"authenticity_token\" value=\"hexeAuth0123456789\"><input name=\"email\">\
                 </form>",
                &[],
            ),
        ),
        F::new(
            c,
            "trap_token_attr_order",
            Case::Trap("token-attr-order"),
            QUIET,
            page(
                "<form method=\"post\" action=\"/profile\"><input value=\"hexeCsrf0123456789\" \
                 name=\"__RequestVerificationToken\" type=\"hidden\"><input name=\"email\"></form>",
                &[],
            ),
        ),
        // Plan §17.6: token detection ignores attribute order and quoting.
        F::new(
            c,
            "trap_token_unquoted_attrs",
            Case::Trap("token-attr-order"),
            QUIET,
            page(
                "<form method=post action=/profile><input value=hexeCsrf0123456789 \
                 type=hidden name=csrf><input name=email></form>",
                &[],
            ),
        ),
        F::new(
            c,
            "trap_samesite_session",
            Case::Trap("samesite-session"),
            QUIET,
            page(
                "<form method=\"post\" action=\"/profile\"><input name=\"email\"></form>",
                &[&lax],
            ),
        ),
        // The form's method in upper case after other attributes.
        F::new(
            c,
            "var_attr_order",
            Case::Variant("attr-order"),
            FIRE,
            page(
                "<FORM action=\"/profile\" class=\"wide\" METHOD=\"POST\"><input name=\"email\">\
                 </FORM>",
                &[],
            ),
        ),
    ]
}

/// `cookie-sent-over-http` (native; low · certain; SR5 record
/// `docs/design/scanner/checks/cookie-sent-over-http.md`: a cookie with a
/// non-empty value travelling over cleartext HTTP — `Set-Cookie` on the
/// response or `Cookie` on the request. Deletion cookies (empty value) are
/// inconclusive; the value is never recorded, only the name.)
pub fn cookie_sent_over_http() -> Vec<F> {
    let c = "cookie-sent-over-http";
    let sid = session_value(5);
    let secret = session_value(6);
    let on_http = |cookie: String| Ex::http(get("/login", &[]), sets(&[cookie]));
    vec![
        // Matched: Set-Cookie on a cleartext response.
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Low, Band::Certain),
            on_http(format!("sessionid={sid}; Path=/")),
        )
        .evidence(in_resp("sessionid=")),
        // Not matched: the same cookie only over HTTPS.
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(
                get("/login", &[]),
                sets(&[format!("sessionid={sid}; Path=/")]),
            ),
        ),
        // No cookie on the cleartext exchange at all.
        F::new(
            c,
            "trap_no_cookie",
            Case::Trap("no-cookie"),
            QUIET,
            Ex::http(get("/login", &[]), html(HARDENED, PAGE)),
        ),
        // A deletion cookie is inconclusive, quiet.
        F::new(
            c,
            "trap_deletion",
            Case::Trap("deletion"),
            QUIET,
            on_http("sessionid=; Max-Age=0; Path=/".to_owned()),
        ),
        F::new(
            c,
            "trap_empty_value",
            Case::Trap("empty-value"),
            QUIET,
            on_http("sessionid=; Path=/".to_owned()),
        ),
        // Matched on the request side: a Cookie header over cleartext.
        F::new(
            c,
            "var_request_cookie",
            Case::Variant("request-cookie"),
            FIRE,
            Ex::http(
                get("/login", &[&format!("Cookie: sessionid={sid}; theme=dark")]),
                html(HARDENED, PAGE),
            ),
        )
        .evidence(in_req("Cookie: sessionid=")),
        // Request side, empty value only: inconclusive, quiet.
        F::new(
            c,
            "trap_request_empty",
            Case::Trap("request-empty"),
            QUIET,
            Ex::http(get("/login", &["Cookie: sessionid="]), html(HARDENED, PAGE)),
        ),
        // The same request cookie over HTTPS: quiet.
        F::new(
            c,
            "trap_https_request",
            Case::Trap("https-request"),
            QUIET,
            Ex::https(
                get("/login", &[&format!("Cookie: sessionid={sid}")]),
                html(HARDENED, PAGE),
            ),
        ),
        // Duplicate Set-Cookie lines, same name: one issue per host+name.
        F::new(
            c,
            "var_duplicate",
            Case::Variant("duplicate"),
            FIRE,
            Ex::http(
                get("/login", &[]),
                sets(&[
                    format!("sessionid={sid}; Path=/"),
                    format!("sessionid={sid}; Path=/"),
                ]),
            ),
        ),
        // The Secure flag does not help on the exchange actually observed:
        // the value crossed the wire in cleartext (a browser then drops the
        // cookie, but anyone on the path already read it).
        F::new(
            c,
            "var_secure_flag_over_http",
            Case::Variant("secure-flag-over-http"),
            fire(Severity::Low, Band::Certain),
            on_http(format!("sessionid={sid}; Secure; HttpOnly; Path=/")),
        ),
        // Redaction: the value never reaches the issue or the book.
        F::new(
            c,
            "var_masked",
            Case::Variant("masked"),
            FIRE,
            on_http(format!("sessionid={secret}; Path=/")),
        )
        .masked(secret),
    ]
}

/// Every cookie/caching/form fixture.
pub fn all() -> Vec<F> {
    let mut v = Vec::new();
    v.extend(cookie_flags());
    v.extend(cookie_domain_broad());
    v.extend(cookie_prefix_violation());
    v.extend(cookie_sent_over_http());
    v.extend(cacheable_sensitive());
    v.extend(form_without_csrf_token());
    v
}

crate::passive_tests!(cookie_flags_tests, "cookie-flags";
    tp, twin, trap_deletion_max_age, trap_deletion_expires, trap_preference,
    trap_odd_case_complete, var_odd_case, var_second_set_cookie,
    var_samesite_none_without_secure, var_non_session_entropy,
    adv_var_flags_in_value, adv_trap_expires_comma, adv_var_third_set_cookie,
    adv_var_only_secure_missing);
crate::passive_tests!(cookie_domain_broad_tests, "cookie-domain-broad";
    tp, twin, trap_host_only, var_leading_dot, var_attr_case,
    adv_trap_domain_upper_case);
crate::passive_tests!(cookie_prefix_violation_tests, "cookie-prefix-violation";
    tp, twin, trap_secure_prefix_valid, var_host_path, var_host_no_secure,
    var_secure_no_secure, var_mixed_case,
    adv_trap_prefix_in_value);
crate::passive_tests!(cookie_sent_over_http_tests, "cookie-sent-over-http";
    tp, twin, trap_no_cookie, trap_deletion, trap_empty_value, var_request_cookie,
    trap_request_empty, trap_https_request, var_duplicate, var_masked,
    var_secure_flag_over_http);
crate::passive_tests!(cacheable_sensitive_tests, "cacheable-sensitive";
    tp, twin, trap_no_store, trap_static_asset, var_set_cookie_s_maxage, var_authorization,
    var_expires_future,
    adv_trap_public_no_store);
crate::passive_tests!(form_without_csrf_token_tests, "form-without-csrf-token";
    tp, twin, trap_get_form, trap_token_other_name, trap_token_attr_order,
    trap_token_unquoted_attrs, trap_samesite_session, var_attr_order);
