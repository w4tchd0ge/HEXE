//! Disclosure and surface (plan §5): `error-text-in-traffic`,
//! `internal-address-disclosure`, `source-map-reference`,
//! `directory-listing`, `graphql-surface`, `api-description-exposed`,
//! `reflection-inventory`.

use hexe_core::findings::Severity;

use crate::fixture::{get, grade, post_json, Band, Case, Expect};
use crate::passive::{
    get_on, html, in_req, in_resp, json, resp, Ex, PassiveFixture as F, HARDENED, LAB_HOST, PAGE,
};

fn fire(s: Severity, b: Band) -> Expect {
    Expect::Fire(Some(grade(s, b)))
}

const FIRE: Expect = Expect::Fire(None);
const QUIET: Expect = Expect::Quiet;

/// A hardened HTML page with `body` inside `<body>`.
fn page(body: &str) -> String {
    html(
        HARDENED,
        &format!("<!doctype html><html><head><title>Shop</title></head><body>{body}</body></html>"),
    )
}

/// A hardened response with `status`, content type `ctype` and `body`.
fn typed(status: u16, ctype: &str, body: &str) -> String {
    let ct = format!("Content-Type: {ctype}");
    let mut h: Vec<&str> = vec![ct.as_str()];
    h.extend_from_slice(HARDENED);
    resp(status, &h, body)
}

const SQL_ERR: &str = "You have an error in your SQL syntax; check the manual that corresponds \
     to your MySQL server version for the right syntax to use near '' at line 1";
const PY_TRACE: &str = "Traceback (most recent call last):\n  File \"/srv/app/views.py\", line \
     12, in orders\n    rows = parse(q)\nValueError: unbalanced input";
const TPL_ERR: &str = "jinja2.exceptions.TemplateSyntaxError: unexpected end of template";

/// `error-text-in-traffic` (TOML; low · firm; key host + path template +
/// family).
pub fn error_text_in_traffic() -> Vec<F> {
    let c = "error-text-in-traffic";
    let err_page = |text: &str| {
        Ex::https(
            get("/orders/7", &[]),
            typed(
                500,
                "text/html; charset=utf-8",
                &format!("<html><body><h1>Error</h1><pre>{text}</pre></body></html>"),
            ),
        )
    };
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Low, Band::Firm),
            err_page(SQL_ERR),
        )
        .evidence(in_resp("error in your SQL syntax")),
        F::new(c, "twin", Case::Twin, QUIET, err_page("An error occurred.")),
        // Q6 (decided): a documentation page lowers the issue to tentative.
        F::new(
            c,
            "trap_docs_page",
            Case::Trap("docs-page"),
            fire(Severity::Low, Band::Tentative),
            Ex::https(
                get("/docs/errors", &[]),
                page(&format!(
                    "<h1>Troubleshooting</h1><p>A failing view prints:</p><pre>{PY_TRACE}</pre>"
                )),
            ),
        ),
        F::new(
            c,
            "var_json_trace",
            Case::Variant("json-trace"),
            FIRE,
            Ex::https(
                get("/api/orders/7", &[]),
                typed(
                    500,
                    "application/json",
                    &format!(
                        "{{\"error\":{{\"trace\":{}}}}}",
                        serde_json::to_string(PY_TRACE).expect("json")
                    ),
                ),
            ),
        )
        .evidence(in_resp("Traceback (most recent call last)")),
        F::new(
            c,
            "var_template_family",
            Case::Variant("template-family"),
            FIRE,
            err_page(TPL_ERR),
        ),
    ]
}

/// `internal-address-disclosure` (native; info · firm).
pub fn internal_address_disclosure() -> Vec<F> {
    let c = "internal-address-disclosure";
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Firm),
            Ex::https(
                get("/status", &[]),
                page("<p>upstream 10.20.30.40:8080 timed out</p>"),
            ),
        )
        .evidence(in_resp("10.20.30.40")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(
                get("/status", &[]),
                page("<p>upstream 203.0.113.40:8080 timed out</p>"),
            ),
        ),
        // A lab target addressed by its own private IP.
        F::new(
            c,
            "trap_own_address",
            Case::Trap("own-address"),
            QUIET,
            Ex::http(
                get_on(LAB_HOST, "/status", &[]),
                page(&format!("<p>served by {LAB_HOST}</p>")),
            )
            .at_host(LAB_HOST),
        ),
        F::new(
            c,
            "trap_version_string",
            Case::Trap("version-string"),
            QUIET,
            Ex::https(
                get("/", &[]),
                page("<script src=\"/static/app.js?v=10.0.0.1\"></script>"),
            ),
        ),
        F::new(
            c,
            "var_json_string",
            Case::Variant("json-string"),
            FIRE,
            Ex::https(
                get("/api/health", &[]),
                json(HARDENED, "{\"backend\":\"192.168.1.20\",\"ok\":true}"),
            ),
        )
        .evidence(in_resp("192.168.1.20")),
        F::new(
            c,
            "var_backend_header",
            Case::Variant("backend-header"),
            FIRE,
            Ex::https(
                get("/", &[]),
                html(
                    &[HARDENED, &["X-Backend-Server: app-01.corp"]].concat(),
                    PAGE,
                ),
            ),
        )
        .evidence(in_resp("app-01.corp")),
        F::new(
            c,
            "var_internal_name",
            Case::Variant("internal-name"),
            FIRE,
            Ex::https(
                get("/status", &[]),
                page("<p>db: orders-db.internal unreachable</p>"),
            ),
        ),
        F::new(
            c,
            "var_ipv6_link_local",
            Case::Variant("ipv6-link-local"),
            FIRE,
            Ex::https(
                get("/status", &[]),
                page("<p>bound to fe80::1ff:fe23:4567:890a</p>"),
            ),
        ),
    ]
}

/// `source-map-reference` (TOML; info · certain).
pub fn source_map_reference() -> Vec<F> {
    let c = "source-map-reference";
    let js = |body: &str, extra: &[&str]| {
        let mut h = vec!["Content-Type: application/javascript"];
        h.extend_from_slice(extra);
        Ex::https(get("/static/app.js", &[]), resp(200, &h, body))
    };
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Certain),
            js("console.log(1);\n//# sourceMappingURL=app.js.map\n", &[]),
        )
        .evidence(in_resp("sourceMappingURL=app.js.map")),
        F::new(c, "twin", Case::Twin, QUIET, js("console.log(1);\n", &[])),
        F::new(
            c,
            "trap_html_text",
            Case::Trap("html-text"),
            QUIET,
            Ex::https(
                get("/docs/build", &[]),
                page("<p>Add a sourceMappingURL=app.js.map comment to your bundle.</p>"),
            ),
        ),
        F::new(
            c,
            "var_header",
            Case::Variant("header"),
            FIRE,
            js("console.log(1);\n", &["SourceMap: /static/app.js.map"]),
        )
        .evidence(in_resp("SourceMap: /static/app.js.map")),
        F::new(
            c,
            "var_css",
            Case::Variant("css"),
            FIRE,
            Ex::https(
                get("/static/site.css", &[]),
                resp(
                    200,
                    &["Content-Type: text/css"],
                    "body{margin:0}\n/*# sourceMappingURL=site.css.map */\n",
                ),
            ),
        ),
    ]
}

/// `directory-listing` (TOML; low · firm).
pub fn directory_listing() -> Vec<F> {
    let c = "directory-listing";
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Low, Band::Firm),
            Ex::https(
                get("/backup/", &[]),
                html(
                    &[],
                    "<html><head><title>Index of /backup</title></head><body>\
                     <h1>Index of /backup</h1><pre><a href=\"../\">../</a>\n\
                     <a href=\"notes.txt\">notes.txt</a>   01-Jan-2026 10:00   12\n</pre>\
                     </body></html>",
                ),
            ),
        )
        .evidence(in_resp("Index of /backup")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(get("/backup/", &[]), page("<p>Nothing here.</p>")),
        ),
        F::new(
            c,
            "trap_page_about_listings",
            Case::Trap("about-listings"),
            QUIET,
            Ex::https(
                get("/docs/hardening", &[]),
                page(
                    "<h1>Turn off directory listings</h1><p>An auto-index page is titled \
                     with the folder name; disable autoindex in the server config.</p>",
                ),
            ),
        ),
        F::new(
            c,
            "var_iis",
            Case::Variant("iis"),
            FIRE,
            Ex::https(
                get("/backup/", &[]),
                html(
                    &[],
                    "<html><head><title>shop.test - /backup/</title></head><body>\
                     <H1>shop.test - /backup/</H1><hr>\n\n<pre><A HREF=\"/\">[To Parent \
                     Directory]</A><br><br> 1/1/2026 10:00 AM 12 <A HREF=\"/backup/notes.txt\">\
                     notes.txt</A><br></pre><hr></body></html>",
                ),
            ),
        ),
        F::new(
            c,
            "var_lowercase",
            Case::Variant("lowercase"),
            FIRE,
            Ex::https(
                get("/files/", &[]),
                html(
                    &[],
                    "<html><head><title>index of /files/</title></head><body>\
                     <h1>index of /files/</h1><hr><pre><a href=\"../\">../</a>\n</pre>\
                     </body></html>",
                ),
            ),
        ),
    ]
}

/// `graphql-surface` (native; info · certain).
pub fn graphql_surface() -> Vec<F> {
    let c = "graphql-surface";
    let gql = |body: &str| {
        Ex::https(
            post_json("/graphql", "{\"query\":\"{ me { name } }\"}", &[]),
            json(HARDENED, body),
        )
    };
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Certain),
            gql(
                "{\"data\":{\"__schema\":{\"queryType\":{\"name\":\"Query\"},\
                 \"types\":[{\"kind\":\"OBJECT\",\"name\":\"Query\"}]}}}",
            ),
        )
        .evidence(in_resp("__schema")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            gql("{\"data\":{\"me\":{\"name\":\"alice\"}}}"),
        ),
        F::new(
            c,
            "trap_page_discussing_graphql",
            Case::Trap("about-graphql"),
            QUIET,
            Ex::https(
                get("/docs/api", &[]),
                page("<p>Query the __schema field to introspect a GraphQL API.</p>"),
            ),
        ),
        F::new(
            c,
            "var_suggestions",
            Case::Variant("suggestions"),
            FIRE,
            gql(
                "{\"errors\":[{\"message\":\"Cannot query field \\\"nme\\\" on type \
                 \\\"User\\\". Did you mean \\\"name\\\"?\"}]}",
            ),
        )
        .evidence(in_resp("Did you mean")),
    ]
}

/// `api-description-exposed` (TOML; info · certain).
pub fn api_description_exposed() -> Vec<F> {
    let c = "api-description-exposed";
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Certain),
            Ex::https(
                get("/openapi.json", &[]),
                json(
                    &[],
                    "{\"openapi\":\"3.0.3\",\"info\":{\"title\":\"Shop\",\"version\":\"1\"},\
                     \"paths\":{\"/items\":{}}}",
                ),
            ),
        )
        .evidence(in_resp("\"openapi\"")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(get("/api/items", &[]), json(&[], "{\"items\":[]}")),
        ),
        F::new(
            c,
            "trap_doc_link",
            Case::Trap("doc-link"),
            QUIET,
            Ex::https(
                get("/docs", &[]),
                page("<a href=\"/openapi.json\">API description (OpenAPI 3)</a>"),
            ),
        ),
        F::new(
            c,
            "var_yaml",
            Case::Variant("yaml"),
            FIRE,
            Ex::https(
                get("/openapi.yaml", &[]),
                resp(
                    200,
                    &["Content-Type: application/yaml"],
                    "openapi: 3.0.3\ninfo:\n  title: Shop\n  version: '1'\npaths:\n  /items: {}\n",
                ),
            ),
        ),
        F::new(
            c,
            "var_swagger2",
            Case::Variant("swagger-2"),
            FIRE,
            Ex::https(
                get("/swagger.json", &[]),
                json(
                    &[],
                    "{\"swagger\":\"2.0\",\"info\":{\"title\":\"Shop\",\"version\":\"1\"},\
                     \"paths\":{}}",
                ),
            ),
        ),
        F::new(
            c,
            "var_wsdl",
            Case::Variant("wsdl"),
            FIRE,
            Ex::https(
                get("/service?wsdl", &[]),
                resp(
                    200,
                    &["Content-Type: text/xml"],
                    "<?xml version=\"1.0\"?><definitions name=\"Shop\" \
                     xmlns=\"http://schemas.xmlsoap.org/wsdl/\"><portType name=\"ShopPort\"/>\
                     </definitions>",
                ),
            ),
        ),
    ]
}

/// `reflection-inventory` (native; info · firm; key host + path template +
/// param).
pub fn reflection_inventory() -> Vec<F> {
    let c = "reflection-inventory";
    vec![
        F::new(
            c,
            "tp",
            Case::Tp,
            fire(Severity::Info, Band::Firm),
            Ex::https(
                get("/search?q=hexeRefl8", &[]),
                page("<p>Results for hexeRefl8</p>"),
            ),
        )
        .evidence(in_resp("hexeRefl8"))
        .evidence(in_req("hexeRefl8")),
        F::new(
            c,
            "twin",
            Case::Twin,
            QUIET,
            Ex::https(get("/search?q=hexeRefl8", &[]), page("<p>No results.</p>")),
        ),
        // The value is on the page without the parameter too.
        F::new(
            c,
            "trap_response_constant",
            Case::Trap("constant"),
            QUIET,
            Ex::https(
                get("/page?section=storefront", &[]),
                page("<nav>storefront</nav><p>Welcome</p>"),
            ),
        )
        .prior(Ex::https(
            get("/page", &[]),
            page("<nav>storefront</nav><p>Welcome</p>"),
        )),
        F::new(
            c,
            "trap_common_values",
            Case::Trap("common"),
            QUIET,
            Ex::https(
                get("/list?active=true&page=123", &[]),
                page("<p>active=true, page 123</p>"),
            ),
        ),
        F::new(
            c,
            "trap_short_value",
            Case::Trap("short"),
            QUIET,
            Ex::https(
                get("/search?q=abc12", &[]),
                page("<p>Results for abc12</p>"),
            ),
        ),
        F::na(
            c,
            "trap_proxy_echo_header",
            Case::Trap("proxy-echo"),
            "plan §5 does not name the request echo header the proxy adds (ambiguous; \
             see the SC2 baseline, plan problems)",
        ),
        F::new(
            c,
            "var_url_encoded",
            Case::Variant("url-encoded"),
            FIRE,
            Ex::https(
                get("/login?next=/account/orders", &[]),
                page("<a href=\"/signin?next=%2Faccount%2Forders\">Sign in</a>"),
            ),
        ),
    ]
}

/// Every disclosure fixture.
pub fn all() -> Vec<F> {
    let mut v = Vec::new();
    v.extend(error_text_in_traffic());
    v.extend(internal_address_disclosure());
    v.extend(source_map_reference());
    v.extend(directory_listing());
    v.extend(graphql_surface());
    v.extend(api_description_exposed());
    v.extend(reflection_inventory());
    v
}

crate::passive_tests!(error_text_in_traffic_tests, "error-text-in-traffic";
    tp, twin, trap_docs_page, var_json_trace, var_template_family,
    adv_var_chunk_split);
crate::passive_tests!(internal_address_disclosure_tests, "internal-address-disclosure";
    tp, twin, trap_own_address, trap_version_string, var_json_string, var_backend_header,
    var_internal_name, var_ipv6_link_local,
    adv_trap_longer_number, adv_trap_172_32, adv_var_172_31, adv_trap_request_x_forwarded_for);
crate::passive_tests!(source_map_reference_tests, "source-map-reference";
    tp, twin, trap_html_text, var_header, var_css);
crate::passive_tests!(directory_listing_tests, "directory-listing";
    tp, twin, trap_page_about_listings, var_iis, var_lowercase);
crate::passive_tests!(graphql_surface_tests, "graphql-surface";
    tp, twin, trap_page_discussing_graphql, var_suggestions);
crate::passive_tests!(api_description_exposed_tests, "api-description-exposed";
    tp, twin, trap_doc_link, var_yaml, var_swagger2, var_wsdl);
crate::passive_tests!(reflection_inventory_tests, "reflection-inventory";
    tp, twin, trap_response_constant, trap_common_values, trap_short_value, var_url_encoded);
