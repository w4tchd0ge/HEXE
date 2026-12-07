//! Secrets, credentials and tokens (plan §5): `secret-in-response`,
//! `credentials-in-url`, `jwt-in-query`, `jwt-weak-claims`,
//! `basic-auth-over-http`, `password-in-get`. Every key-shaped value is
//! built at run time from a fixed seed (`crate::passive::fake*`); none is a
//! real secret.

use hexe_core::findings::Severity;

use crate::fixture::{get, grade, post_form, Band, Case, Expect};
use crate::passive::{
    b64, b64url, fake, fake_access_key_id, fake_code_host_token, fake_pem, html, in_req, in_resp,
    json, jwt, pem_marker, resp, session_value, Ex, PassiveFixture as F, ALNUM, HARDENED, HEX,
};

fn fire(s: Severity, b: Band) -> Expect {
    Expect::Fire(Some(grade(s, b)))
}

const FIRE: Expect = Expect::Fire(None);
const QUIET: Expect = Expect::Quiet;

/// A JSON response with `body`.
fn js(body: &str) -> String {
    json(HARDENED, body)
}

/// `secret-in-response` (native; high · firm, certain for a PEM block; key
/// host + secret hash; the value is masked).
pub fn secret_in_response() -> Vec<F> {
    let c = "secret-in-response";
    let key_id = fake_access_key_id(11);
    let token = fake_code_host_token(12);
    let pem = fake_pem(13);
    let cfg = |body: String| Ex::https(get("/api/config", &[]), js(&body));
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::High, Band::Firm),
            cfg(format!("{{\"storage\":{{\"accessKeyId\":\"{key_id}\"}}}}")),
        )
        .evidence(in_resp(key_id.clone()))
        .masked(key_id.clone()),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            cfg("{\"storage\":{\"region\":\"eu-west-1\"}}".to_owned()),
        ),
        // Low entropy after the prefix.
        F::new(
            c,
            "trap_placeholder",
            Case::Trap("placeholder"),
            QUIET,
            cfg(format!(
                "{{\"storage\":{{\"accessKeyId\":\"{}{}XXXXXXXXXXXXXXXX\"}}}}",
                "AK", "IA"
            )),
        ),
        F::new(
            c,
            "trap_xxxx",
            Case::Trap("xxxx"),
            QUIET,
            cfg("{\"apiKey\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"}".to_owned()),
        ),
        // A documentation string marked as an example.
        F::new(
            c,
            "trap_documented_example",
            Case::Trap("doc-example"),
            QUIET,
            Ex::https(
                get("/docs/tokens", &[]),
                html(
                    HARDENED,
                    &format!(
                        "<p>Example token (not valid): <code>{}</code></p>",
                        fake_code_host_token(14)
                    ),
                ),
            ),
        ),
        F::new(
            c,
            "var_pem_block",
            Case::Variant("pem"),
            fire(Severity::High, Band::Certain),
            Ex::https(
                get("/debug/keys", &[]),
                resp(200, &["Content-Type: text/plain"], &pem),
            ),
        )
        .evidence(in_resp(pem_marker()))
        .masked(pem.lines().nth(1).unwrap_or_default().to_owned()),
        // The PEM block inside a JSON string: `\n` and `\/` escapes split
        // the key's lines and its base64 characters.
        F::new(
            c,
            "var_json_escaped_pem",
            Case::Variant("json-escaped"),
            FIRE,
            cfg(format!(
                "{{\"tls\":{{\"key\":{}}}}}",
                serde_json::to_string(&pem)
                    .expect("json")
                    .replace('/', "\\/")
            )),
        ),
        F::new(
            c,
            "var_base64_pem",
            Case::Variant("base64-pem"),
            FIRE,
            cfg(format!(
                "{{\"tls\":{{\"keyB64\":\"{}\"}}}}",
                b64(pem.as_bytes())
            )),
        ),
        F::new(
            c,
            "var_code_host_token",
            Case::Variant("code-host-token"),
            FIRE,
            cfg(format!("{{\"ci\":{{\"token\":\"{token}\"}}}}")),
        )
        .masked(token.clone()),
    ]
}

/// `credentials-in-url` (native; medium · firm).
pub fn credentials_in_url() -> Vec<F> {
    let c = "credentials-in-url";
    let key = fake(21, 24, ALNUM);
    let page = || html(HARDENED, "<p>ok</p>");
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Medium, Band::Firm),
            Ex::https(
                get(&format!("/export?format=csv&api_key={key}"), &[]),
                page(),
            ),
        )
        .evidence(in_req(format!("api_key={key}"))),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(get("/export?format=csv", &[]), page()),
        ),
        F::new(
            c,
            "trap_empty_value",
            Case::Trap("empty"),
            QUIET,
            Ex::https(get("/export?format=csv&api_key=", &[]), page()),
        ),
        // Plan §5: a `token` that may be a CSRF token on a GET form is
        // reported tentative, not dropped.
        F::new(
            c,
            "trap_csrf_token_tentative",
            Case::Trap("csrf-token"),
            fire(Severity::Medium, Band::Tentative),
            Ex::https(
                get(&format!("/search?q=shoes&token={}", fake(22, 32, HEX)), &[]),
                page(),
            ),
        ),
        F::new(
            c,
            "var_userinfo",
            Case::Variant("userinfo"),
            FIRE,
            Ex::http(
                "GET http://alice:hexeS3cretPw@shop.test/ HTTP/1.1\r\nHost: shop.test\r\n\r\n",
                page(),
            ),
        )
        .evidence(in_req("alice:hexeS3cretPw@")),
        F::new(
            c,
            "var_referer",
            Case::Variant("referer"),
            FIRE,
            Ex::https(
                get(
                    "/next",
                    &[&format!(
                        "Referer: https://shop.test/reset?session={}",
                        session_value(23)
                    )],
                ),
                page(),
            ),
        ),
        F::new(
            c,
            "var_encoded_key_name",
            Case::Variant("encoded-key"),
            FIRE,
            Ex::https(get(&format!("/export?api%5Fkey={key}"), &[]), page()),
        ),
    ]
}

/// The JWT header/payload pieces (benign claims, fake signature).
fn hs256(payload: &str) -> String {
    jwt("{\"alg\":\"HS256\",\"typ\":\"JWT\"}", payload)
}

const IAT: u64 = 1_767_225_600; // 2026-01-01

/// `jwt-in-query` (native; low · certain).
pub fn jwt_in_query() -> Vec<F> {
    let c = "jwt-in-query";
    let tok = hs256(&format!(
        "{{\"sub\":\"hexe-user\",\"iat\":{IAT},\"exp\":{}}}",
        IAT + 3600
    ));
    let page = || html(HARDENED, "<p>ok</p>");
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Low, Band::Certain),
            Ex::https(get(&format!("/download?access_token={tok}"), &[]), page()),
        )
        .evidence(in_req(tok.clone())),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(get("/download?file=report.pdf", &[]), page()),
        ),
        // Dotted base64 of non-JSON.
        F::new(
            c,
            "trap_dotted_non_jwt",
            Case::Trap("dotted-non-jwt"),
            QUIET,
            Ex::https(
                get(
                    &format!(
                        "/download?v={}.{}.{}",
                        b64url(b"hello there"),
                        b64url(b"general kenobi"),
                        b64url(b"x")
                    ),
                    &[],
                ),
                page(),
            ),
        ),
        F::new(
            c,
            "var_location",
            Case::Variant("location"),
            FIRE,
            Ex::https(
                get("/sso/callback", &[]),
                resp(
                    302,
                    &[&format!("Location: https://app.shop.test/cb?token={tok}")],
                    "",
                ),
            ),
        )
        .evidence(in_resp(tok.clone())),
    ]
}

/// `jwt-weak-claims` (native; medium for `alg: none`, else low · certain;
/// key host + issuer).
pub fn jwt_weak_claims() -> Vec<F> {
    let c = "jwt-weak-claims";
    let none = jwt(
        "{\"alg\":\"none\",\"typ\":\"JWT\"}",
        &format!(
            "{{\"iss\":\"shop\",\"sub\":\"hexe-user\",\"iat\":{IAT},\"exp\":{}}}",
            IAT + 3600
        ),
    );
    let good = hs256(&format!(
        "{{\"iss\":\"shop\",\"sub\":\"hexe-user\",\"iat\":{IAT},\"exp\":{}}}",
        IAT + 3600
    ));
    let no_exp = hs256(&format!(
        "{{\"iss\":\"shop\",\"sub\":\"hexe-user\",\"iat\":{IAT}}}"
    ));
    let long = hs256(&format!(
        "{{\"iss\":\"shop\",\"sub\":\"hexe-user\",\"iat\":{IAT},\"exp\":{}}}",
        IAT + 60 * 86_400
    ));
    let login = |tok: &str| {
        Ex::https(
            post_form("/login", "user=alice&pass=hexeP4ss", &[]),
            js(&format!("{{\"access_token\":\"{tok}\"}}")),
        )
    };
    let jwe = format!(
        "{}.{}.{}.{}.{}",
        b64url(b"{\"alg\":\"RSA-OAEP\",\"enc\":\"A256GCM\"}"),
        b64url(fake(31, 32, ALNUM).as_bytes()),
        b64url(fake(32, 12, ALNUM).as_bytes()),
        b64url(fake(33, 40, ALNUM).as_bytes()),
        b64url(fake(34, 16, ALNUM).as_bytes())
    );
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Medium, Band::Certain),
            login(&none),
        )
        .evidence(in_resp(none.clone())),
        F::new(c, "twin", Case::Twin, QUIET, login(&good)),
        F::new(c, "trap_jwe", Case::Trap("jwe"), QUIET, login(&jwe)),
        F::new(
            c,
            "trap_dotted_non_jwt",
            Case::Trap("dotted-non-jwt"),
            QUIET,
            login(&format!(
                "{}.{}.{}",
                b64url(b"not json"),
                b64url(b"also not json"),
                b64url(b"sig")
            )),
        ),
        F::new(
            c,
            "var_no_exp",
            Case::Variant("no-exp"),
            fire(Severity::Low, Band::Certain),
            login(&no_exp),
        ),
        F::new(
            c,
            "var_long_lifetime",
            Case::Variant("long-lifetime"),
            fire(Severity::Low, Band::Certain),
            login(&long),
        ),
        F::new(
            c,
            "var_cookie",
            Case::Variant("cookie"),
            FIRE,
            Ex::https(
                get("/", &[]),
                html(
                    &[
                        HARDENED,
                        &[format!(
                            "Set-Cookie: auth={none}; Path=/; Secure; HttpOnly; SameSite=Lax"
                        )
                        .as_str()],
                    ]
                    .concat(),
                    "<p>hi</p>",
                ),
            ),
        ),
        F::new(
            c,
            "var_authorization",
            Case::Variant("authorization"),
            FIRE,
            Ex::https(
                get("/api/me", &[&format!("Authorization: Bearer {no_exp}")]),
                js("{\"user\":\"alice\"}"),
            ),
        )
        .evidence(in_req(no_exp.clone())),
    ]
}

/// `basic-auth-over-http` (native; medium · certain; the value is masked).
pub fn basic_auth_over_http() -> Vec<F> {
    let c = "basic-auth-over-http";
    let cred = b64(b"admin:hexeB4sicPw");
    let req = |name: &str| get("/admin", &[&format!("{name}: Basic {cred}")]);
    let page = || html(HARDENED, "<p>admin</p>");
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Medium, Band::Certain),
            Ex::http(req("Authorization"), page()),
        )
        .evidence(in_req("Authorization: Basic"))
        .masked(cred.clone()),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(req("Authorization"), page()),
        ),
        F::new(
            c,
            "var_lowercase_scheme",
            Case::Variant("lowercase"),
            FIRE,
            Ex::http(
                get("/admin", &[&format!("authorization: basic {cred}")]),
                page(),
            ),
        )
        .masked(cred.clone()),
    ]
}

/// `password-in-get` (native; medium · firm; the value is masked).
pub fn password_in_get() -> Vec<F> {
    let c = "password-in-get";
    let pw = "hexeP4ssw0rdValue";
    let page = || html(HARDENED, "<p>ok</p>");
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Medium, Band::Firm),
            Ex::https(
                get(&format!("/login?username=alice&password={pw}"), &[]),
                page(),
            ),
        )
        .evidence(in_req("password="))
        .masked(pw),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(
                post_form("/login", &format!("username=alice&password={pw}"), &[]),
                page(),
            ),
        ),
        F::new(
            c,
            "trap_empty_value",
            Case::Trap("empty"),
            QUIET,
            Ex::https(get("/login?username=alice&password=", &[]), page()),
        ),
        F::new(
            c,
            "trap_policy_name",
            Case::Trap("policy-name"),
            QUIET,
            Ex::https(get("/settings?password_policy=strict", &[]), page()),
        ),
        // The page's GET form names the password field `secret`.
        F::new(
            c,
            "var_form_get",
            Case::Variant("form-get"),
            FIRE,
            Ex::https(get(&format!("/signin?user=alice&secret={pw}"), &[]), page()),
        )
        .prior(Ex::https(
            get("/signin-form", &[]),
            html(
                HARDENED,
                "<form method=\"get\" action=\"/signin\"><input name=\"user\">\
                 <input type=\"password\" name=\"secret\"></form>",
            ),
        ))
        .masked(pw),
        F::new(
            c,
            "var_json_in_query",
            Case::Variant("json-in-query"),
            FIRE,
            Ex::https(
                get(
                    &format!(
                        "/api/login?q=%7B%22user%22%3A%22alice%22%2C%22password%22%3A%22{pw}%22%7D"
                    ),
                    &[],
                ),
                page(),
            ),
        ),
    ]
}

/// Every secrets fixture.
pub fn all() -> Vec<F> {
    let mut v = Vec::new();
    v.extend(secret_in_response());
    v.extend(credentials_in_url());
    v.extend(jwt_in_query());
    v.extend(jwt_weak_claims());
    v.extend(basic_auth_over_http());
    v.extend(password_in_get());
    v
}

crate::passive_tests!(secret_in_response_tests, "secret-in-response";
    tp, twin, trap_placeholder, trap_xxxx, trap_documented_example, var_pem_block,
    var_json_escaped_pem, var_base64_pem, var_code_host_token,
    adv_var_pem_chunk_split,
    adv_var_sample_rate_nearby, adv_var_sample_rate_snake_case, adv_var_resample_nearby,
    adv_var_sampler_nearby, adv_var_sample_meta_tag, adv_var_sample_query_param,
    adv_var_sample_table_cell);
crate::passive_tests!(credentials_in_url_tests, "credentials-in-url";
    tp, twin, trap_empty_value, trap_csrf_token_tentative, var_userinfo, var_referer,
    var_encoded_key_name,
    adv_trap_name_prefix);
crate::passive_tests!(jwt_in_query_tests, "jwt-in-query";
    tp, twin, trap_dotted_non_jwt, var_location,
    adv_trap_no_dots);
crate::passive_tests!(jwt_weak_claims_tests, "jwt-weak-claims";
    tp, twin, trap_jwe, trap_dotted_non_jwt, var_no_exp, var_long_lifetime, var_cookie,
    var_authorization,
    adv_var_huge_claims, adv_trap_bad_base64,
    adv_trap_lifetime_exactly_30_days, adv_var_lifetime_31_days);
crate::passive_tests!(basic_auth_over_http_tests, "basic-auth-over-http";
    tp, twin, var_lowercase_scheme,
    adv_trap_in_body);
crate::passive_tests!(password_in_get_tests, "password-in-get";
    tp, twin, trap_empty_value, trap_policy_name, var_form_get, var_json_in_query,
    adv_trap_password_in_path);
