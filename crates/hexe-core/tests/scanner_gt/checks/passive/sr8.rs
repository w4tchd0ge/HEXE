//! The SR8 passive checks (records in `docs/design/scanner/checks/`):
//! serialized objects held by the client, debug pages, unprotected
//! ViewState, secrets in a cross-host `Referer`, formulas in CSV exports,
//! private JWKs and passwords over cleartext HTTP. Most cases are traps:
//! ordinary traffic that looks alike. [`other_checks_traffic_is_quiet`] runs
//! the other passive checks' fixtures through all seven.

use hexe_core::findings::Severity;

use crate::fixture::{get, grade, Band, Case, Expect};
use crate::passive::{
    b64, b64url, fake, html, in_req, in_resp, json, jwt, resp, session_value, Ex,
    PassiveFixture as F, ALNUM, HARDENED, PAGE,
};

const QUIET: Expect = Expect::Quiet;

fn fire(s: Severity, b: Band) -> Expect {
    Expect::Fire(Some(grade(s, b)))
}

/// An HTTPS HTML page with `body`.
fn page(body: &str) -> Ex {
    Ex::https(get("/", &[]), html(HARDENED, body))
}

/// A form POST of `body` to `/login` with content type `media`.
fn post(media: &str, body: &str) -> String {
    format!(
        "POST /login HTTP/1.1\r\nHost: shop.test\r\nContent-Type: {media}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

const FORM: &str = "application/x-www-form-urlencoded";

/// A Java stream holding one short string (no object, no class).
fn java() -> String {
    b64(&[0xAC, 0xED, 0, 5, 0x74, 0, 4, b'c', b'a', b'r', b't'])
}

/// An HTTPS request with cookie `prefs=value`.
fn cookie(value: &str) -> Ex {
    Ex::https(
        get("/", &[&format!("Cookie: prefs={value}")]),
        html(HARDENED, PAGE),
    )
}

fn hidden(name: &str, value: &str) -> Ex {
    page(&format!(
        "<html><body><form method=\"post\"><input type=\"hidden\" name=\"{name}\" value=\"{value}\"></form></body></html>"
    ))
}

fn serialized() -> Vec<F> {
    let c = "serialized-object-observed";
    let info = || fire(Severity::Info, Band::Certain);
    let rails = format!("{}--{}", b64(b"\x04\x08{\x06:\x06ai\x06"), session_value(3));
    let mut v = vec![
        F::new(c, "tp", Case::Tp, info(), cookie(&java()))
            .evidence(in_req("Cookie: prefs="))
            .masked(java()),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            cookie("eyJ0aGVtZSI6ImxpZ2h0In0="),
        ),
        F::new(
            c,
            "var_php_cookie",
            Case::Variant("php-cookie"),
            info(),
            cookie("a%3A1%3A%7Bs%3A4%3A%22lang%22%3Bs%3A2%3A%22en%22%3B%7D"),
        ),
        F::new(
            c,
            "var_php_hidden_field",
            Case::Variant("php-hidden-field"),
            info(),
            hidden("cart", "O:4:&quot;Cart&quot;:1:{s:1:&quot;n&quot;;i:2;}"),
        )
        .evidence(in_resp("O:4:&quot;Cart&quot;")),
        F::new(
            c,
            "var_signed_cookie_set",
            Case::Variant("signed-cookie-set"),
            info(),
            Ex::https(
                get("/", &[]),
                html(&[&format!("Set-Cookie: _shop={rails}; HttpOnly")], PAGE),
            ),
        )
        .evidence(in_resp("Set-Cookie: _shop=")),
        F::new(
            c,
            "var_query_parameter",
            Case::Variant("query-parameter"),
            info(),
            Ex::https(
                get(&format!("/cart?state={}", java().replace('+', "%2B")), &[]),
                html(HARDENED, PAGE),
            ),
        ),
        F::new(
            c,
            "var_body_parameter",
            Case::Variant("body-parameter"),
            info(),
            Ex::https(
                post(FORM, &format!("state={}", java().replace('=', "%3D"))),
                html(HARDENED, PAGE),
            ),
        ),
    ];
    for (slug, value) in [
        ("trap_session_id", session_value(5)),
        ("trap_random_base64", b64(fake(9, 48, ALNUM).as_bytes())),
        ("trap_jwt", jwt("{\"alg\":\"HS256\"}", "{\"sub\":\"1\"}")),
        ("trap_prefix_only", "rO0ABQ==".to_owned()),
        ("trap_consent_string", "a:1|b:0|v:2".to_owned()),
        (
            "trap_analytics_id",
            "GA1.2.1234567890.1700000000".to_owned(),
        ),
    ] {
        v.push(F::new(
            c,
            slug,
            Case::Trap("cookie-value"),
            QUIET,
            cookie(&value),
        ));
    }
    v.push(F::new(
        c,
        "trap_article_text",
        Case::Trap("article-text"),
        QUIET,
        page(&format!(
            "<html><body><p>A stream looks like <code>{}</code>.</p></body></html>",
            java()
        )),
    ));
    v
}

/// The body of a Django debug page, cut to its structure.
const DJANGO: &str = "<html><body><div id=\"summary\"><h1>KeyError at /cart</h1></div>\
     <div id=\"explanation\"><p>You're seeing this error because you have <code>DEBUG = True</code> in your\n\
     Django settings file.</p></div></body></html>";

fn err(body: &str) -> Ex {
    Ex::https(
        get("/cart", &[]),
        resp(500, &["Content-Type: text/html"], body),
    )
}

fn debug() -> Vec<F> {
    let c = "debug-page";
    let medium = || fire(Severity::Medium, Band::Certain);
    let console = |on: &str| {
        err(&format!(
            "<html><head><title>KeyError // Werkzeug Debugger</title><script>var CONSOLE_MODE = false, EVALEX = {on};</script></head></html>"
        ))
    };
    vec![
        F::new(c, "tp", Case::Tp, medium(), err(DJANGO))
            .evidence(in_resp("<code>DEBUG = True</code>")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            err("<html><body><h1>Server Error (500)</h1></body></html>"),
        ),
        F::new(
            c,
            "var_console_on",
            Case::Variant("console-on"),
            fire(Severity::High, Band::Certain),
            console("true"),
        ),
        F::new(c, "var_console_off", Case::Variant("console-off"), medium(), console("false")),
        F::new(
            c,
            "var_aspnet_detailed",
            Case::Variant("aspnet-detailed"),
            medium(),
            err("<html><body bgcolor=\"white\"><span><H1>Server Error in '/' Application.</H1></span><b>Stack Trace:</b> <br><pre>[x]</pre></body></html>"),
        ),
        F::new(
            c,
            "var_phpinfo",
            Case::Variant("phpinfo"),
            medium(),
            page("<html><head><title>PHP 8.3.1 - phpinfo()</title></head><body><h1 class=\"p\">PHP Version 8.3.1</h1></body></html>"),
        ),
        F::new(
            c,
            "var_symfony_header",
            Case::Variant("symfony-header"),
            medium(),
            Ex::https(
                get("/", &[]),
                html(&["X-Debug-Token-Link: https://shop.test/_profiler/0a1b2c"], PAGE),
            ),
        )
        .evidence(in_resp("X-Debug-Token-Link")),
        // A forum post with the pasted page, markup intact: status 200.
        F::new(
            c,
            "trap_forum_post_pasted_page",
            Case::Trap("forum-post-pasted-page"),
            QUIET,
            page(DJANGO),
        ),
        // An article about the page: its markup is escaped.
        F::new(
            c,
            "trap_article_quotes_page",
            Case::Trap("article-quotes-page"),
            QUIET,
            page("<html><body><p>With <code>DEBUG = True</code> in your Django settings file you get this page:</p><pre>&lt;div id=\"traceback\"&gt;</pre></body></html>"),
        ),
        F::new(
            c,
            "trap_phpinfo_mentioned",
            Case::Trap("phpinfo-mentioned"),
            QUIET,
            page("<html><head><title>How to read phpinfo()</title></head><body><h1>PHP Version support</h1></body></html>"),
        ),
        // The remote-safe error page: no details, so no debug mode.
        F::new(
            c,
            "trap_aspnet_generic_error",
            Case::Trap("aspnet-generic-error"),
            QUIET,
            err("<html><body><h1>Server Error in '/' Application.</h1><b>Details:</b> To enable the details, change customErrors.</body></html>"),
        ),
        F::new(
            c,
            "trap_json_with_markers",
            Case::Trap("json-with-markers"),
            QUIET,
            Ex::https(get("/api/post", &[]), json(HARDENED, &format!("{{\"html\":{DJANGO:?}}}"))),
        ),
    ]
}

/// Serialized state: Pair(Pair("1234567", null), null).
const STATE: &[u8] = b"\xFF\x01\x0F\x0F\x05\x071234567\x64\x64";

fn state_page(value: &str, extra: &str) -> Ex {
    page(&format!(
        "<html><body><form method=\"post\" action=\"./cart.aspx\"><input type=\"hidden\" name=\"__VIEWSTATE\" id=\"__VIEWSTATE\" value=\"{value}\" />{extra}</form></body></html>"
    ))
}

fn viewstate() -> Vec<F> {
    let c = "viewstate-without-mac";
    let with_hash = |n: usize| {
        let mut v = STATE.to_vec();
        v.extend_from_slice(fake(11, n, ALNUM).as_bytes());
        b64(&v)
    };
    let mut v = vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Medium, Band::Certain),
            state_page(&b64(STATE), ""),
        )
        .evidence(in_resp(b64(STATE)))
        .masked(b64(STATE)),
        F::new(c, "twin", Case::Twin, QUIET, state_page(&with_hash(32), "")),
    ];
    for (slug, value, extra) in [
        ("trap_sha1_hash", with_hash(20), ""),
        // Encrypted state has no readable header.
        (
            "trap_encrypted",
            b64(fake(13, 160, ALNUM).as_bytes()),
            "<input type=\"hidden\" name=\"__VIEWSTATEENCRYPTED\" value=\"\" />",
        ),
        ("trap_empty", String::new(), ""),
        (
            "trap_split_over_fields",
            b64(STATE),
            "<input type=\"hidden\" name=\"__VIEWSTATEFIELDCOUNT\" value=\"2\" />",
        ),
        ("trap_cut_short", b64(&STATE[..9]), ""),
        ("trap_not_base64", "%%%".to_owned(), ""),
    ] {
        v.push(F::new(
            c,
            slug,
            Case::Trap("protected-or-unreadable"),
            QUIET,
            state_page(&value, extra),
        ));
    }
    v
}

/// A request to another in-scope host whose page was `referer`.
fn from(referer: &str) -> Ex {
    from_to(crate::passive::LAB_HOST, referer)
}

/// A request to `host` whose page was `referer`.
fn from_to(host: &str, referer: &str) -> Ex {
    Ex::https(
        crate::passive::get_on(host, "/w.js", &[&format!("Referer: {referer}")]),
        resp(204, &[], ""),
    )
    .at_host(host)
}

/// A host no fixture's scope covers.
const THIRD: &str = "cdn.other.test";

fn referer() -> Vec<F> {
    let c = "referer-leakage";
    let key = fake(17, 32, ALNUM);
    let token = jwt("{\"alg\":\"HS256\"}", "{\"sub\":\"1\"}");
    let medium = || fire(Severity::Medium, Band::Firm);
    let url = |q: &str| format!("https://shop.test/reset?{q}");
    let mut v = vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            medium(),
            from(&url(&format!("api_key={key}"))),
        )
        .evidence(in_req("api_key="))
        .masked(key.clone()),
        F::new(c, "twin", Case::Twin, QUIET, from("https://shop.test/")),
        F::new(
            c,
            "var_jwt_any_name",
            Case::Variant("jwt-any-name"),
            medium(),
            from(&url(&format!("t={token}"))),
        )
        .masked(token),
        F::new(
            c,
            "var_bare_token",
            Case::Variant("bare-token"),
            fire(Severity::Medium, Band::Tentative),
            from(&url(&format!("token={key}"))),
        ),
        F::new(
            c,
            "var_subdomain",
            Case::Variant("subdomain"),
            medium(),
            Ex::https(
                crate::passive::get_on(
                    crate::passive::APP_HOST,
                    "/w.js",
                    &[&format!("Referer: {}", url(&format!("api_key={key}")))],
                ),
                resp(204, &[], ""),
            )
            .at_host(crate::passive::APP_HOST),
        ),
        F::new(
            c,
            "trap_out_of_scope_page",
            Case::Trap("out-of-scope-page"),
            QUIET,
            from(&format!("https://sso.other.test/reset?api_key={key}")),
        ),
        F::new(
            c,
            "var_third_party",
            Case::Variant("receiver-out-of-scope"),
            medium(),
            from_to(THIRD, &url(&format!("api_key={key}"))),
        )
        .evidence(in_req("api_key="))
        .masked(key.clone()),
        F::new(
            c,
            "trap_third_party_out_of_scope_page",
            Case::Trap("nothing-in-scope"),
            QUIET,
            from_to(
                THIRD,
                &format!("https://sso.other.test/reset?api_key={key}"),
            ),
        ),
        F::new(
            c,
            "trap_third_party_no_referer",
            Case::Trap("no-referer"),
            QUIET,
            Ex::https(
                crate::passive::get_on(THIRD, &format!("/w.js?api_key={key}"), &[]),
                resp(204, &[], ""),
            )
            .at_host(THIRD),
        ),
        F::new(
            c,
            "trap_third_party_malformed_referer",
            Case::Trap("malformed-referer"),
            QUIET,
            from_to(THIRD, &format!("https://shop.test:x/reset?api_key={key}")),
        ),
        F::new(
            c,
            "trap_same_host",
            Case::Trap("same-host"),
            QUIET,
            Ex::https(
                get(
                    "/w.js",
                    &[&format!("Referer: {}", url(&format!("api_key={key}")))],
                ),
                resp(204, &[], ""),
            ),
        ),
    ];
    for (slug, q) in [
        (
            "trap_search_and_page",
            "q=shoes&page=2&sort=price".to_owned(),
        ),
        ("trap_campaign", format!("utm_source=mail&gclid={key}")),
        (
            "trap_flags_named_like_secrets",
            "auth=true&session=1&token=".to_owned(),
        ),
        (
            "trap_words",
            "session=building-reliable-systems&auth=top-10-reliable-systems".to_owned(),
        ),
        ("trap_oauth_code_state", format!("code={key}&state={key}")),
    ] {
        v.push(F::new(
            c,
            slug,
            Case::Trap("ordinary-query"),
            QUIET,
            from(&url(&q)),
        ));
    }
    v
}

fn csv_ex(body: &str) -> Ex {
    Ex::https(
        get("/export", &[]),
        resp(200, &["Content-Type: text/csv; charset=utf-8"], body),
    )
}

/// A download of `body` under a generic type, named `file`.
fn download(file: &str, body: &str) -> Ex {
    Ex::https(
        get("/export", &[]),
        resp(
            200,
            &[
                "Content-Type: application/octet-stream",
                &format!("Content-Disposition: attachment; filename=\"{file}\""),
            ],
            body,
        ),
    )
}

fn csv() -> Vec<F> {
    let c = "csv-formula-cell";
    let lead = || fire(Severity::Low, Band::Tentative);
    let mut v = vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            lead(),
            csv_ex("name,total\nhexe,=SUM(B1:B2)\n"),
        )
        .evidence(in_resp("=SUM(B1:B2)")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            csv_ex("name,total\nhexe,'=SUM(B1:B2)\n"),
        ),
        F::new(
            c,
            "var_quoted_semicolon",
            Case::Variant("quoted-semicolon"),
            lead(),
            csv_ex("name;total\r\n\"hexe\";\"=A1+B1\"\r\n"),
        ),
        F::new(
            c,
            "var_by_file_name",
            Case::Variant("by-file-name"),
            lead(),
            download("orders.csv", "name,total\nhexe,@SUM(B1:B2)\n"),
        ),
        F::new(
            c,
            "var_plus_calculation",
            Case::Variant("plus-calculation"),
            lead(),
            csv_ex("name,total\nhexe,+A1+B1\n"),
        ),
        // An archive named after the file in it.
        F::new(
            c,
            "trap_zipped_csv_name",
            Case::Trap("zipped-csv-name"),
            QUIET,
            download("orders.csv.zip", "PK,=SUM(B1:B2)\n"),
        ),
        F::new(
            c,
            "trap_binary_content",
            Case::Trap("binary-content"),
            QUIET,
            download("orders.csv", "PK\u{3}\u{4}\u{0}\n=A1+B1,2\n"),
        ),
        F::new(
            c,
            "trap_remarks_in_brackets",
            Case::Trap("remarks-in-brackets"),
            QUIET,
            csv_ex("line,amount\n-EBITDA(adj.),4\n-VAT(19%),1\n+49-30-1234567,-A1\n"),
        ),
    ];
    for (slug, body) in [
        (
            "trap_numbers_and_phones",
            "id,balance,phone\n1,-12.50,+49 30 1234567\n2,+3,+1 (555) 010-0000\n",
        ),
        (
            "trap_dashes_and_handles",
            "a,b,c\n-,--,@hexe\n- item (new),@hexe (admin),-n/a\n",
        ),
        (
            "trap_leading_zero_idiom",
            "zip,name\n=\"00123\",a\n\"=\"\"00456\"\"\",b\n",
        ),
        (
            "trap_formula_inside_a_cell",
            "note,n\n\"use a,=SUM(A1) there\",1\nx =SUM(A1),2\n",
        ),
        ("trap_html_error_page", "<html><p>a,=SUM(A1),b</p></html>"),
    ] {
        v.push(F::new(
            c,
            slug,
            Case::Trap("ordinary-cells"),
            QUIET,
            csv_ex(body),
        ));
    }
    v
}

/// A JWK of type RSA; `d` is the private exponent, if given.
fn jwk(d: Option<&str>) -> String {
    let d = d.map_or(String::new(), |d| format!(",\"d\":\"{d}\""));
    format!(
        "{{\"kty\":\"RSA\",\"kid\":\"1\",\"use\":\"sig\",\"n\":\"{}\",\"e\":\"AQAB\"{d}}}",
        fake(21, 342, ALNUM)
    )
}

fn private_jwk() -> Vec<F> {
    let c = "private-jwk-in-response";
    let secret = b64url(fake(23, 32, ALNUM).as_bytes());
    let get_json = |body: String| Ex::https(get("/api/keys", &[]), json(HARDENED, &body));
    let high = || fire(Severity::High, Band::Certain);
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            high(),
            get_json(format!("{{\"keys\":[{}]}}", jwk(Some(&secret)))),
        )
        .evidence(in_resp(secret.clone()))
        .masked(secret.clone()),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            get_json(format!("{{\"keys\":[{},{}]}}", jwk(None), jwk(None))),
        ),
        F::new(
            c,
            "var_symmetric",
            Case::Variant("symmetric"),
            fire(Severity::Medium, Band::Firm),
            get_json(format!(
                "{{\"cfg\":{{\"key\":{{\"kty\":\"oct\",\"k\":\"{secret}\"}}}}}}"
            )),
        )
        .masked(secret.clone()),
        // Clear Key: the licence's purpose is to hand over the key.
        F::new(
            c,
            "trap_clear_key_licence",
            Case::Trap("clear-key-licence"),
            QUIET,
            get_json(format!(
                "{{\"keys\":[{{\"kty\":\"oct\",\"kid\":\"LwVHf8JLtPrv2GUXFW2v_A\",\"k\":\"{secret}\"}}],\"type\":\"temporary\"}}"
            )),
        ),
        // Cut in the middle of the document: nothing is claimed.
        F::new(
            c,
            "trap_cut_document",
            Case::Trap("cut-document"),
            QUIET,
            get_json(format!("{{\"keys\":[{},{{\"kty\":", jwk(Some(&secret)))),
        ),
        F::new(
            c,
            "trap_documented_example",
            Case::Trap("documented-example"),
            QUIET,
            get_json(format!(
                "{{\"openapi\":\"3.0.0\",\"components\":{{\"example\":{}}}}}",
                jwk(Some(&secret))
            )),
        ),
        F::new(
            c,
            "trap_masked_member",
            Case::Trap("masked-member"),
            QUIET,
            get_json(format!("[{},{}]", jwk(Some("***")), jwk(Some("REDACTED")))),
        ),
        F::new(
            c,
            "trap_other_d_member",
            Case::Trap("other-d-member"),
            QUIET,
            get_json(format!(
                "{{\"path\":{{\"kty\":\"line\",\"d\":\"{secret}\"}}}}"
            )),
        ),
    ]
}

fn password() -> Vec<F> {
    let c = "password-over-http";
    let pw = fake(29, 14, ALNUM);
    let form = format!("user=hexe&password={pw}");
    let medium = || fire(Severity::Medium, Band::Certain);
    let ok = || html(&[], PAGE);
    let sent = |media: &str, body: &str| Ex::http(post(media, body), ok());
    vec![
        F::new(c, "tp", Case::Tp, medium(), sent(FORM, &form))
            .evidence(in_req("password"))
            .masked(pw.clone()),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(post(FORM, &form), ok()),
        ),
        F::new(
            c,
            "var_json_nested",
            Case::Variant("json-nested"),
            medium(),
            sent(
                "application/json",
                &format!("{{\"login\":{{\"user\":\"hexe\",\"password\":\"{pw}\"}}}}"),
            ),
        )
        .evidence(in_req("\"password\""))
        .masked(pw.clone()),
        // A lab on this machine: nothing between browser and server.
        F::new(
            c,
            "trap_loopback",
            Case::Trap("loopback"),
            QUIET,
            sent(FORM, &form).at_host("127.0.0.1"),
        ),
        F::new(
            c,
            "trap_empty_mask_or_flag",
            Case::Trap("empty-mask-or-flag"),
            QUIET,
            sent(FORM, "password=&new_password=********&pass=1&passwd=true"),
        ),
        F::new(
            c,
            "trap_button_label",
            Case::Trap("button-label"),
            QUIET,
            sent(FORM, "email=a%40shop.test&reset_password=Send+link"),
        ),
        F::new(
            c,
            "var_reset_field",
            Case::Variant("reset-field"),
            medium(),
            sent(FORM, &format!("reset_password={pw}1")),
        ),
        F::new(
            c,
            "trap_setting_named_like_it",
            Case::Trap("setting-named-like-it"),
            QUIET,
            sent(
                FORM,
                "password_policy=strict&show_password_hint=always&compass=north",
            ),
        ),
        F::new(
            c,
            "trap_json_non_string",
            Case::Trap("json-non-string"),
            QUIET,
            sent(
                "application/json",
                "{\"password\":null,\"pass\":true,\"pwd\":12345678}",
            ),
        ),
    ]
}

/// Every SR8 fixture.
pub fn all() -> Vec<F> {
    let mut v = serialized();
    v.extend(debug());
    v.extend(viewstate());
    v.extend(referer());
    v.extend(csv());
    v.extend(private_jwk());
    v.extend(password());
    v
}

crate::passive_tests!(serialized_tests, "serialized-object-observed";
    tp, twin, var_php_cookie, var_php_hidden_field, var_signed_cookie_set, var_query_parameter,
    var_body_parameter, trap_session_id, trap_random_base64, trap_jwt, trap_prefix_only,
    trap_consent_string, trap_analytics_id, trap_article_text);
crate::passive_tests!(debug_page_tests, "debug-page";
    tp, twin, var_console_on, var_console_off, var_aspnet_detailed, var_phpinfo,
    var_symfony_header, trap_forum_post_pasted_page, trap_article_quotes_page, trap_phpinfo_mentioned,
    trap_aspnet_generic_error, trap_json_with_markers);
crate::passive_tests!(viewstate_tests, "viewstate-without-mac";
    tp, twin, trap_sha1_hash, trap_encrypted, trap_empty, trap_split_over_fields, trap_cut_short,
    trap_not_base64);
crate::passive_tests!(referer_tests, "referer-leakage";
    tp, twin, var_jwt_any_name, var_bare_token, var_subdomain, var_third_party,
    trap_third_party_out_of_scope_page, trap_third_party_no_referer,
    trap_third_party_malformed_referer, trap_same_host,
    trap_out_of_scope_page, trap_search_and_page, trap_campaign, trap_words, trap_flags_named_like_secrets, trap_oauth_code_state);
crate::passive_tests!(csv_tests, "csv-formula-cell";
    tp, twin, var_quoted_semicolon, var_by_file_name, var_plus_calculation,
    trap_zipped_csv_name, trap_binary_content, trap_remarks_in_brackets, trap_numbers_and_phones,
    trap_dashes_and_handles, trap_leading_zero_idiom, trap_formula_inside_a_cell,
    trap_html_error_page);
crate::passive_tests!(private_jwk_tests, "private-jwk-in-response";
    tp, twin, var_symmetric, trap_clear_key_licence, trap_cut_document, trap_documented_example, trap_masked_member, trap_other_d_member);
crate::passive_tests!(password_tests, "password-over-http";
    tp, twin, var_json_nested, trap_loopback, trap_button_label, var_reset_field,
    trap_empty_mask_or_flag,
    trap_setting_named_like_it, trap_json_non_string);

/// The seven checks of this module.
const SR8: [&str; 7] = [
    "serialized-object-observed",
    "debug-page",
    "viewstate-without-mac",
    "referer-leakage",
    "csv-formula-cell",
    "private-jwk-in-response",
    "password-over-http",
];

/// The false-positive rate over traffic no SR8 check was written against:
/// every fixture of the *other* passive checks (pages, APIs, cookies, CORS,
/// tokens, errors). A hit is allowed only where the exchange really shows
/// the condition, and those are named here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn other_checks_traffic_is_quiet() {
    let mut read = 0;
    let mut hits = Vec::new();
    for f in crate::catalogue::passive() {
        if SR8.contains(&f.check) || !f.expect.runs() {
            continue;
        }
        let run = crate::passive::run_passive(&f, crate::passive::POpts::default())
            .await
            .unwrap_or_else(|e| panic!("{}: {e}", f.id));
        read += 1 + f.prior.len();
        for check in SR8 {
            if !run.entries(check).is_empty() {
                hits.push(format!("{check} on {}", f.id));
            }
        }
    }
    println!(
        "SR8 on {read} exchanges of other checks: {} hits {hits:?}",
        hits.len()
    );
    assert!(read > 300, "HARNESS ERROR: only {read} exchanges");
    assert_eq!(hits, Vec::<String>::new());
}

/// A leak `referer-leakage` reports is not reported by `credentials-in-url`
/// again; one it leaves alone still is. One from a page out of scope is
/// nobody's finding here (SCANNER-1).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_leaked_credential_is_reported_once() {
    for (slug, credentials) in [
        ("tp", 0),
        ("trap_same_host", 1),
        ("trap_out_of_scope_page", 0),
    ] {
        let f = crate::passive::pfixture("referer-leakage", slug);
        let run = crate::passive::run_passive(&f, crate::passive::POpts::default())
            .await
            .unwrap_or_else(|e| panic!("{}: {e}", f.id));
        assert_eq!(
            run.entries("credentials-in-url").len(),
            credentials,
            "{slug}"
        );
    }
}

/// The checks that report a row whose response is `head` plus `body`.
fn fired(ex: &Ex, response: &[u8]) -> Vec<String> {
    use hexe_core::history::{HistoryId, ToolSource};
    use hexe_core::scanner::{PassiveExchange, PassiveRunner};
    let runner = PassiveRunner::builtin()
        .expect("built-ins")
        .with_scope(crate::passive::scope());
    runner
        .inspect(&PassiveExchange {
            id: HistoryId(1),
            source: &ToolSource::Proxy,
            target: &ex.target(),
            request: ex.request.as_bytes(),
            response: Some(response),
        })
        .into_iter()
        .map(|i| i.check_id.clone())
        .collect()
}

/// Every check that reads a response body sees through `Content-Encoding`,
/// and a body cut anywhere, compressed or not, is judged without a panic.
#[test]
fn compressed_and_cut_bodies() {
    use std::io::Write as _;
    for check in [
        "debug-page",
        "viewstate-without-mac",
        "csv-formula-cell",
        "private-jwk-in-response",
    ] {
        let f = crate::passive::pfixture(check, "tp");
        let raw = f.main.response.clone().unwrap_or_default();
        let (head, body) = raw.split_once("\r\n\r\n").expect("a head");
        let head: String = head
            .split("\r\n")
            .filter(|l| !l.starts_with("Content-Length"))
            .map(|l| format!("{l}\r\n"))
            .collect();
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(body.as_bytes()).expect("gzip");
        let packed = e.finish().expect("gzip");
        let mut whole = format!("{head}Content-Encoding: gzip\r\n\r\n").into_bytes();
        let start = whole.len();
        whole.extend_from_slice(&packed);
        assert!(
            fired(&f.main, &whole).iter().any(|c| c == check),
            "{check}: not seen in a compressed body"
        );
        for cut in (start..whole.len()).step_by(7) {
            let _ = fired(&f.main, &whole[..cut]);
        }
        let plain = format!("{head}\r\n{body}").into_bytes();
        for cut in (head.len()..plain.len()).step_by(7) {
            let _ = fired(&f.main, &plain[..cut]);
        }
    }
}

/// SR8 review: more leaking parameters than a row may book are not lost;
/// `credentials-in-url` reports those `referer-leakage` has no place for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_leaked_credential_is_lost_to_the_cap() {
    let token = jwt("{\"alg\":\"HS256\"}", "{\"sub\":\"1\"}");
    let mut query: Vec<String> = (0..20).map(|i| format!("t{i}={token}")).collect();
    query.push(format!("api_key={}", fake(31, 32, ALNUM)));
    let mut f = crate::passive::pfixture("referer-leakage", "tp");
    f.main = from(&format!("https://shop.test/?{}", query.join("&")));
    let run = crate::passive::run_passive(&f, crate::passive::POpts::default())
        .await
        .unwrap_or_else(|e| panic!("{}: {e}", f.id));
    assert_eq!(run.entries("referer-leakage").len(), 16);
    let rest = run.entries("credentials-in-url");
    assert!(
        rest.iter().any(|e| e.issue.name.contains("api_key")),
        "api_key was reported by neither check"
    );
}

/// SR8 review: a form that repeats or multiplies password fields yields no
/// more issues than a row may book.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_form_full_of_passwords_is_bounded() {
    let mut f = crate::passive::pfixture("password-over-http", "tp");
    let body: String = (0..5_000)
        .map(|i| format!("u{i}_password=abcd1&"))
        .collect();
    f.main = Ex::http(post(FORM, &body), html(&[], PAGE));
    let run = crate::passive::run_passive(&f, crate::passive::POpts::default())
        .await
        .unwrap_or_else(|e| panic!("{}: {e}", f.id));
    assert_eq!(run.entries("password-over-http").len(), 16);
}

// --- SR8.a: a receiving host out of scope ---------------------------------------

/// A plugin passive check that counts the rows it is shown.
struct Witness {
    meta: hexe_core::plugin::SurfaceMeta,
    seen: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl hexe_core::plugin::PassiveCheck for Witness {
    fn meta(&self) -> &hexe_core::plugin::SurfaceMeta {
        &self.meta
    }
    fn inspect(
        &self,
        _: &hexe_core::plugin::ObservedExchange<'_>,
        _: &hexe_core::plugin::PluginContext,
    ) -> Vec<hexe_core::plugin::PluginFinding> {
        self.seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Vec::new()
    }
}

/// The built-in runner over the fixtures' scope.
fn runner() -> hexe_core::scanner::PassiveRunner {
    hexe_core::scanner::PassiveRunner::builtin()
        .expect("built-ins")
        .with_scope(crate::passive::scope())
}

/// What `runner` reports on one row of `source`.
fn inspect(
    runner: &hexe_core::scanner::PassiveRunner,
    source: &hexe_core::history::ToolSource,
    ex: &Ex,
) -> Vec<hexe_core::scanner::Issue> {
    runner.inspect(&hexe_core::scanner::PassiveExchange {
        id: hexe_core::history::HistoryId(1),
        source,
        target: &ex.target(),
        request: ex.request.as_bytes(),
        response: ex.response.as_deref().map(str::as_bytes),
    })
}

/// A new store that `runner` observes.
async fn observed(runner: &hexe_core::scanner::PassiveRunner) -> hexe_core::history::HistoryStore {
    let store = hexe_core::history::HistoryStore::open_in_memory(
        hexe_core::history::StoreOptions::default(),
    )
    .await
    .expect("store");
    store.set_insert_observer(runner.observer());
    store
}

/// Shows `runner` the request of `ex` as proxied row `row`, and books what
/// it finds.
fn see(runner: &hexe_core::scanner::PassiveRunner, row: i64, ex: &Ex) {
    runner.observe(&hexe_core::scanner::PassiveExchange {
        id: hexe_core::history::HistoryId(row),
        source: &hexe_core::history::ToolSource::Proxy,
        target: &ex.target(),
        request: ex.request.as_bytes(),
        response: None,
    });
}

/// A leak to a third party is one issue of the in-scope page, however often
/// it repeats; the third party is named as the receiver and gets no entry.
/// The issue carries the tag that stops every offer to send its request, in
/// the book's file too. The scope stays as it was, no row is added, and a
/// sweep finds nothing new.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_third_party_leak_is_one_issue_of_the_page() {
    use hexe_core::scanner::{IssueBook, IssueQuery, IssueSource, THIRD_PARTY_TAG};
    use std::sync::{Arc, Mutex};
    let key = fake(17, 32, ALNUM);
    let told = Arc::new(Mutex::new(Vec::new()));
    let sink = told.clone();
    let scope = crate::passive::scope();
    let before = scope.get();
    let runner = hexe_core::scanner::PassiveRunner::builtin()
        .expect("built-ins")
        .with_scope(scope.clone())
        .with_listener(Arc::new(move |target: &hexe_core::net::Target, _, _, _| {
            sink.lock().expect("sink").push(target.host.clone());
        }));
    let store = observed(&runner).await;
    let pages = [
        "https://shop.test/a",
        "https://SHOP.test./b",
        "https://shop.test:443/c",
    ];
    for page in pages {
        let ex = from_to(THIRD, &format!("{page}?api_key={key}"));
        crate::passive::store_ex(&store, &ex, None)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    }
    runner.drain().await;

    let book = runner.issue_book();
    assert_eq!(book.len(), 1, "{}", crate::passive::describe_book(&book));
    let entry = &book.entries()[0];
    assert_eq!(entry.key.check_id, "referer-leakage");
    assert_eq!(
        (entry.key.scheme, entry.key.host.as_str(), entry.key.port),
        (hexe_core::net::Scheme::Https, "shop.test", 443)
    );
    assert_eq!(entry.occurrences, pages.len());
    assert_eq!(
        entry.issue.name,
        format!("Referer leaked to {THIRD}: api_key")
    );
    let detail = entry.issue.info.description.clone().unwrap_or_default();
    assert!(detail.starts_with(THIRD), "receiver not first: {detail}");
    let file = book.to_jsonl();
    assert!(!file.contains(&key), "the secret is in the book");
    assert_eq!(*told.lock().expect("told"), ["shop.test"; 3]);

    let tags = &entry.issue.tags;
    assert!(tags.iter().any(|t| t == THIRD_PARTY_TAG), "{tags:?}");
    let (stored, skipped) = IssueBook::from_jsonl_bytes(file.as_bytes());
    assert_eq!(skipped, 0);
    let rows = stored.query(&IssueQuery {
        source: IssueSource::Passive,
        limit: 1,
    });
    assert!(rows[0].third_party, "the tag is not in the file");
    // A receiver in scope is no third party.
    let ex = from(&format!("https://shop.test/a?api_key={key}"));
    let found = inspect(&runner, &hexe_core::history::ToolSource::Proxy, &ex);
    let leak = found.iter().find(|i| i.check_id == "referer-leakage");
    let tags = &leak.expect("the leak in scope").tags;
    assert!(!tags.iter().any(|t| t == THIRD_PARTY_TAG), "{tags:?}");

    let sweep = runner.sweep(&store).await.expect("sweep");
    assert_eq!((sweep.rows, sweep.issues), (3, 0));
    assert_eq!(runner.issue_book().entries()[0].occurrences, pages.len());
    assert_eq!(store.len().await.expect("len"), 3, "a row was added");
    assert_eq!(*scope.get(), *before, "the scope changed");
}

/// Two receivers of one parameter are two leaks, told apart by their titles;
/// one receiver in three spellings is one.
#[test]
fn each_third_party_is_its_own_leak() {
    let runner = runner();
    let page = format!("https://shop.test/?api_key={}", fake(17, 32, ALNUM));
    let hosts = [
        THIRD,
        "stats.other.test",
        "CDN.other.test",
        "cdn.other.test.",
    ];
    for (row, host) in (1..).zip(hosts) {
        see(&runner, row, &from_to(host, &page));
    }
    let book = runner.issue_book();
    let titles: Vec<&str> = book
        .entries()
        .iter()
        .map(|e| e.issue.name.as_str())
        .collect();
    assert_eq!(
        titles,
        [
            "Referer leaked to cdn.other.test: api_key",
            "Referer leaked to stats.other.test: api_key",
        ]
    );
}

/// The receiver is named before the parameter: a JWT counts under any name,
/// and a name of any length leaves the receiver and the advice in view.
#[test]
fn a_long_parameter_name_does_not_hide_the_receiver() {
    let token = jwt("{\"alg\":\"HS256\"}", "{\"sub\":\"1\"}");
    let page = format!("https://shop.test/?{}={token}", "n".repeat(3_000));
    let ex = from_to(THIRD, &page);
    let found = inspect(&runner(), &hexe_core::history::ToolSource::Proxy, &ex);
    assert_eq!(found.len(), 1);
    let cut = format!("{}…", "n".repeat(64));
    assert_eq!(found[0].name, format!("Referer leaked to {THIRD}: {cut}"));
    let detail = found[0].info.description.clone().unwrap_or_default();
    assert!(detail.starts_with(THIRD), "{detail}");
    assert!(detail.contains("Referrer-Policy"), "{detail}");
}

/// A third party picks its own host names. A page is listed with a bounded
/// number of its leaks, the rest are counted on one entry that says so, and
/// they push nothing else out. Seeing the same rows again adds nothing.
#[test]
fn a_page_lists_32_third_parties_and_counts_the_rest() {
    use hexe_core::scanner::{MAX_THIRD_PARTY_PER_PAGE, THIRD_PARTY_TAG};
    const MORE: usize = 8;
    let runner = runner();
    let key = fake(17, 32, ALNUM);
    let page = format!("https://shop.test/?api_key={key}");
    // The oldest entry, so the first one an over-full book would drop.
    see(&runner, 1, &from(&page));
    let before = runner.issue_book().len();
    assert!(before > 0, "nothing booked for the row in scope");
    let host = |n: usize| format!("n{n}.other.test");
    for pass in 0..2 {
        for (row, n) in (2..).zip(0..MAX_THIRD_PARTY_PER_PAGE + MORE) {
            see(&runner, row, &from_to(&host(n), &page));
        }
        let book = runner.issue_book();
        assert_eq!(
            book.len(),
            before + MAX_THIRD_PARTY_PER_PAGE + 1,
            "pass {pass}"
        );
        let rest = book.entries().last().expect("an entry");
        assert!(rest.issue.name.contains("not listed"), "{rest:?}");
        assert_eq!(rest.occurrences, MORE, "pass {pass}");
        assert_eq!(rest.key.host, "shop.test");
        assert!(rest.issue.tags.iter().any(|t| t == THIRD_PARTY_TAG));
    }
    // A receiver that is listed keeps its own count, and another page its
    // own list.
    see(&runner, 100, &from_to(&host(0), &page));
    let other = format!("https://app.shop.test/?api_key={key}");
    see(&runner, 101, &from_to(&host(0), &other));
    let book = runner.issue_book();
    assert_eq!(book.len(), before + MAX_THIRD_PARTY_PER_PAGE + 2);
    let counts: Vec<(&str, usize)> = book
        .entries()
        .iter()
        .filter(|e| e.issue.name == "Referer leaked to n0.other.test: api_key")
        .map(|e| (e.key.host.as_str(), e.occurrences))
        .collect();
    assert_eq!(counts, [("shop.test", 2), ("app.shop.test", 1)]);
}

/// One host in two spellings is one host: nothing leaked to another.
#[test]
fn a_final_dot_does_not_make_another_host() {
    let key = fake(17, 32, ALNUM);
    let leaks = |page: &str, host: &str| {
        let ex = from_to(host, &format!("https://{page}/r?api_key={key}"));
        inspect(&runner(), &hexe_core::history::ToolSource::Proxy, &ex)
            .iter()
            .filter(|i| i.check_id == "referer-leakage")
            .count()
    };
    assert_eq!(leaks("shop.test.", "shop.test"), 0);
    assert_eq!(leaks("SHOP.test", "shop.test."), 0);
    assert_eq!(leaks("shop.test.", "app.shop.test"), 1);
}

/// The exception is one check's: a third party's row that leaks and would
/// set off many other checks reaches no other native check and no plugin.
#[test]
fn no_other_check_sees_a_third_party_row() {
    use hexe_core::history::ToolSource;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let key = fake(17, 32, ALNUM);
    let seen = std::sync::Arc::new(AtomicUsize::new(0));
    let plugins = hexe_core::plugin::PluginRegistry::new();
    let _handle = plugins
        .register_passive_check(
            "t",
            std::sync::Arc::new(Witness {
                meta: hexe_core::plugin::SurfaceMeta::current("t.passive.witness", "witness"),
                seen: seen.clone(),
            }),
        )
        .expect("register");
    let runner = runner().with_plugins(plugins);
    let loud = |host: &str| {
        Ex::http(
            crate::passive::get_on(
                host,
                &format!("/w?password={key}"),
                &[
                    "Authorization: Basic aGV4ZTpwdw==",
                    &format!("Referer: https://shop.test/reset?api_key={key}"),
                ],
            ),
            html(&["Server: Apache/2.4.57 (Unix)", "Set-Cookie: sid=1"], PAGE),
        )
        .at_host(host)
    };
    let ids = |host: &str| -> Vec<String> {
        inspect(&runner, &ToolSource::Proxy, &loud(host))
            .into_iter()
            .map(|i| i.check_id)
            .collect()
    };
    assert_eq!(ids(THIRD), ["referer-leakage"]);
    assert_eq!(seen.load(Ordering::SeqCst), 0, "a plugin saw the row");
    // The same row to a host in scope: the others and the plugin run.
    assert!(ids(crate::passive::LAB_HOST).len() > 3);
    assert_eq!(seen.load(Ordering::SeqCst), 1);
}

/// Which rows count as a third party's: a proxied one, to a host the scope
/// does not cover (an excluded path of a covered host is not one), with a
/// readable, absolute `Referer` in scope.
#[test]
fn only_a_readable_in_scope_referer_opens_a_third_party_row() {
    use hexe_core::history::ToolSource;
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};
    let key = fake(17, 32, ALNUM);
    let q = format!("?api_key={key}");
    let run = runner();
    let count =
        |source: &ToolSource, referer: &str| inspect(&run, source, &from_to(THIRD, referer)).len();
    let good = format!("https://shop.test/r{q}");
    assert_eq!(count(&ToolSource::Proxy, &good), 1);
    for source in [ToolSource::Recast, ToolSource::Ritual, ToolSource::Scanner] {
        assert_eq!(count(&source, &good), 0, "{source:?}");
    }
    for bad in [
        String::new(),
        q.clone(),
        format!("/r{q}"),
        format!("//shop.test/r{q}"),
        format!("://shop.test/r{q}"),
        format!("ftp://shop.test/r{q}"),
        format!("https://{q}"),
        format!("https://[shop.test/r{q}"),
        format!("https://shop.test:99999/r{q}"),
        format!("https://shop.test\\@evil.test/r{q}"),
        format!("https://shop.test@evil.test/r{q}"),
        format!("https://shop.test.evil.test/r{q}"),
        format!("https://evil.test/https://shop.test/r{q}"),
    ] {
        assert_eq!(count(&ToolSource::Proxy, &bad), 0, "{bad}");
    }

    let path = ScopeRule::host("app.shop.test")
        .and_then(|r| r.with_path("/w.js"))
        .expect("rule");
    let scope = Scope::new()
        .include(ScopeRule::host("shop.test").expect("rule"))
        .include(ScopeRule::host("app.shop.test").expect("rule"))
        .exclude(path);
    let run = runner().with_scope(SharedScope::new(scope));
    let ex = from_to(crate::passive::APP_HOST, &good);
    assert!(inspect(&run, &ToolSource::Proxy, &ex).is_empty());
}

/// A rule about another port or protocol of a host, and a rule for any host
/// on one port, leave the host's service covered: its excluded path is still
/// no third party. The port or protocol that is excluded is one, and so is a
/// host excluded the way the site map writes it (scheme, host and port).
#[test]
fn a_covered_service_is_no_third_party() {
    use hexe_core::net::{Scheme, Target};
    use hexe_core::scope::{Protocol, Scope, ScopeRule, SharedScope};
    let app = crate::passive::APP_HOST;
    let ads = "ads.shop.test";
    let page = format!("https://shop.test/r?api_key={}", fake(17, 32, ALNUM));
    let rule = |host: &str| ScopeRule::host(host).expect("host");
    let on = |host: &str, port: &str| rule(host).with_ports(port).expect("port");
    let path = || rule(app).with_path("/w.js").expect("path");
    // The titles for `GET /w.js` to `host`, asked for by the page.
    let leaks = |scope: &Scope, scheme: Scheme, host: &str, port: u16| -> Vec<String> {
        let run = runner().with_scope(SharedScope::new(scope.clone()));
        run.inspect(&hexe_core::scanner::PassiveExchange {
            id: hexe_core::history::HistoryId(1),
            source: &hexe_core::history::ToolSource::Proxy,
            target: &Target::new(scheme, host, port),
            request: from_to(host, &page).request.as_bytes(),
            response: None,
        })
        .into_iter()
        .map(|i| i.name)
        .collect()
    };
    let none: [&str; 0] = [];
    let both = || {
        Scope::new()
            .include(rule("shop.test"))
            .include(rule(app))
            .exclude(path())
    };

    let port = both().exclude(on(app, "8443"));
    assert_eq!(leaks(&port, Scheme::Https, app, 443), none);
    assert_eq!(
        leaks(&port, Scheme::Https, app, 8443),
        ["Referer leaked to app.shop.test:8443: api_key"]
    );

    let plain = both().exclude(rule("*").with_protocol(Protocol::Http));
    assert_eq!(leaks(&plain, Scheme::Https, app, 443), none);
    assert_eq!(
        leaks(&plain, Scheme::Http, app, 80),
        ["Referer leaked to app.shop.test: api_key"]
    );

    let any = Scope::new().include(on("*", "443")).exclude(path());
    assert_eq!(leaks(&any, Scheme::Https, app, 443), none);
    assert_eq!(
        leaks(&any, Scheme::Https, app, 8443),
        ["Referer leaked to app.shop.test:8443: api_key"]
    );

    let map = Scope::new()
        .include(rule("shop.test"))
        .include(rule("*.shop.test"))
        .exclude(on(ads, "443").with_protocol(Protocol::Https));
    assert_eq!(
        leaks(&map, Scheme::Https, ads, 443),
        ["Referer leaked to ads.shop.test: api_key"]
    );
}
