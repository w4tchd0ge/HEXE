//! SC7 checks (plan §8 "SC7 detectors"): the checks that run at the new
//! kinds of point — JWT claims, the XML prolog, the GraphQL document and
//! the multipart file metadata — with TP, safe twin, FP traps and FN
//! variants per check and the standard T5/T6/T9 cases; plus the nested
//! acceptance: existing value checks fire inside `cookie=base64(json)`.
//!
//! Points are found through the plugin boundary (`^<label>#<name>`, see
//! `fixture::find_point`): the built-in detectors registered like a plugin's.
//!
//! Defaults chosen for review (`docs/design/scanner-checks-sc7-baseline.md`):
//! - `jwt-signature-not-verified` runs at any `jwt.claim` (here `sub`),
//!   `jwt-expired-accepted` at `jwt.claim.exp`; both need the baseline
//!   **without** the token to be 401 (the public-page trap), budget 4 + 1.
//! - `xml-external-resolution` runs at the empty `body.xml.prolog` point,
//!   judged by `callback` only (the fixture Oracle mock; a miss is
//!   inconclusive, never "safe").
//! - The GraphQL checks are document checks: they replace the whole
//!   document at its carrier (`body.json.value.query`, `param.query`).
//!   The fixture treats any field name starting with `hexe` as unknown.
//! - The upload checks run at `body.multipart.filename` / `.type`.
//!
//! Built-in payloads stay benign `hexe…` markers and shapes; the external
//! resolution check reaches the out-of-band fixture only.

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;

use hexe_core::findings::Severity;
use hexe_core::scanner::CheckRegistry;

use crate::apps::{dynamic_page, random_500};
use crate::assert::{describe, report_of, run_or_panic};
use crate::checks::sc3::BOTH;
use crate::fixture::{
    app, get, grade, post_json, with_body, AppFactory, Band, Case, Evidence, Expect, Fixture, Run,
    RunOpts, ANY_OAST_WAIT,
};
use crate::req::{percent_decode, Req};
use crate::server::{Ctx, OastMode, Reply, OAST_DOMAIN};

/// The SC7 checks built and held to the bar (plan §8 order).
pub const SC7_CHECKS: &[&str] = &[
    "xml-external-resolution",
    "graphql-introspection-enabled",
    "graphql-field-suggestions",
    "graphql-alias-batching",
    "upload-filename-reflection",
    "upload-type-trust",
];

/// The SC7 checks dropped from the milestone and owed (coordinator
/// decision on the user's "go on", plan §29): their fixtures and tests stay,
/// ignored; the scorecard lists them as deferred, never as misses.
pub const SC7_DEFERRED: &[(&str, &str)] = &[
    (
        "jwt-signature-not-verified",
        "deferred: JWT checks not built in SC7 (plan §29)",
    ),
    (
        "jwt-expired-accepted",
        "deferred: JWT checks not built in SC7 (plan §29)",
    ),
];

/// The SC7 checks that store or hammer something (plan §8: intrusive).
pub const SC7_INTRUSIVE: &[&str] = &[
    "graphql-alias-batching",
    "upload-filename-reflection",
    "upload-type-trust",
];

/// Every SC7 fixture.
pub fn all() -> Vec<Fixture> {
    let mut v = Vec::new();
    v.extend(jwt_signature());
    v.extend(jwt_expired());
    v.extend(xml_external());
    v.extend(graphql_introspection());
    v.extend(graphql_suggestions());
    v.extend(graphql_batching());
    v.extend(upload_filename());
    v.extend(upload_type());
    v
}

// --- JWT ---------------------------------------------------------------------------

const ORDERS: &str = "/api/1/orders";
const ORDERS_PAGE: &str = "<html><body><h1>Your orders</h1><p>3 open orders</p></body></html>";
const UNAUTHORIZED: &str = "<html><body><h1>401</h1><p>Sign in first.</p></body></html>";
/// The fixture's "HMAC" key (the app's own secret; never sent).
const KEY: &str = "hexe-fixture-signing-key";
const JWT_HEADER: &str = r#"{"alg":"HS256","typ":"JWT"}"#;
/// Valid until 2100; issued 2023.
const CLAIMS: &str = r#"{"sub":"alice","iat":1700000000,"exp":4102444800}"#;
/// 2026-12-07, the fixtures' "now" (exp below it is expired).
const NOW: i64 = 1_796_601_600;

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The fixture signature over `header.payload` (a keyed hash standing in
/// for HMAC: the app verifies it, nobody else can mint it).
fn sign(input: &str) -> String {
    URL_SAFE_NO_PAD.encode(fnv(&format!("{KEY}{input}")).to_be_bytes())
}

/// A validly signed token over `claims`.
pub(crate) fn good_token(claims: &str) -> String {
    let input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(JWT_HEADER),
        URL_SAFE_NO_PAD.encode(claims)
    );
    let sig = sign(&input);
    format!("{input}.{sig}")
}

#[derive(Clone, Copy, Default)]
pub(crate) struct JwtApp {
    /// Refuse a token whose signature does not verify.
    pub(crate) verify_sig: bool,
    /// Refuse a token whose `exp` is in the past.
    pub(crate) check_exp: bool,
    /// A public page: 200 whatever the token (the precondition trap).
    pub(crate) public: bool,
    /// Per-response junk around the page.
    pub(crate) dynamic: bool,
}

fn token_of(req: &Req) -> Option<String> {
    req.cookie("token").or_else(|| {
        req.header("authorization")
            .and_then(|v| v.strip_prefix("Bearer ").map(str::to_owned))
    })
}

/// True when `token` is accepted under `o` (shape, signature, expiry).
fn accepted(token: &str, o: JwtApp) -> bool {
    let parts: Vec<&str> = token.split('.').collect();
    let [h, p, s] = parts.as_slice() else {
        return false;
    };
    let Ok(claims) = URL_SAFE_NO_PAD.decode(p) else {
        return false;
    };
    let Ok(claims) = serde_json::from_slice::<serde_json::Value>(&claims) else {
        return false;
    };
    if URL_SAFE_NO_PAD.decode(h).is_err() {
        return false;
    }
    if o.verify_sig && sign(&format!("{h}.{p}")) != *s {
        return false;
    }
    if o.check_exp && claims["exp"].as_i64().is_none_or(|e| e < NOW) {
        return false;
    }
    true
}

pub(crate) fn jwt_app(o: JwtApp) -> AppFactory {
    app(move |req: &Req, ctx: &Ctx| {
        let ok = o.public || token_of(req).is_some_and(|t| accepted(&t, o));
        let page = if ok { ORDERS_PAGE } else { UNAUTHORIZED };
        let body = if o.dynamic {
            dynamic_page(ctx, page)
        } else {
            page.to_owned()
        };
        Reply::new(if ok { 200 } else { 401 }, body)
    })
}

pub(crate) fn jwt_cookie_get() -> String {
    get(
        ORDERS,
        &[&format!("Cookie: theme=dark; token={}", good_token(CLAIMS))],
    )
}

fn jwt_bearer_get() -> String {
    get(
        ORDERS,
        &[&format!("Authorization: Bearer {}", good_token(CLAIMS))],
    )
}

const JSV: &str = "jwt-signature-not-verified";

fn jwt_signature() -> Vec<Fixture> {
    let f = |slug, case, expect, request: String, app: AppFactory| {
        Fixture::new(JSV, slug, case, expect, request, "^jwt.claim#sub", app)
    };
    let unverified = JwtApp::default();
    let verified = JwtApp {
        verify_sig: true,
        ..JwtApp::default()
    };
    vec![
        f(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            jwt_cookie_get(),
            jwt_app(unverified),
        )
        .evidence(Evidence::ProbeTxn),
        f(
            "twin",
            Case::Twin,
            Expect::Quiet,
            jwt_cookie_get(),
            jwt_app(verified),
        ),
        // A public page answers 200 with or without a token: "nothing
        // changed" says nothing about the signature. The baseline without
        // a token is not 401, so the check holds back.
        f(
            "trap_public_page",
            Case::Trap("public-page"),
            Expect::Quiet,
            jwt_cookie_get(),
            jwt_app(JwtApp {
                public: true,
                ..verified
            }),
        ),
        f(
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            jwt_cookie_get(),
            jwt_app(JwtApp {
                dynamic: true,
                ..verified
            }),
        ),
        f(
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            jwt_cookie_get(),
            random_500(jwt_app(verified)),
        ),
        f(
            "var_bearer",
            Case::Variant("header"),
            Expect::Fire(None),
            jwt_bearer_get(),
            jwt_app(unverified),
        ),
        f(
            "var_dynamic",
            Case::Variant("dynamic"),
            Expect::Fire(None),
            jwt_cookie_get(),
            jwt_app(JwtApp {
                dynamic: true,
                ..unverified
            }),
        ),
        Fixture::na(
            JSV,
            "trap_encoded",
            Case::Trap("encoded"),
            "nothing is reflected: the check compares pages, it never reads an echo",
        ),
        Fixture::na(
            JSV,
            "var_nested_json",
            Case::Variant("nested-json"),
            "the point is a JWT claim; nesting is the nested-encoding detector's case",
        ),
    ]
}

const JEA: &str = "jwt-expired-accepted";

fn jwt_expired() -> Vec<Fixture> {
    let f = |slug, case, expect, request: String, app: AppFactory| {
        Fixture::new(JEA, slug, case, expect, request, "^jwt.claim#exp", app)
    };
    let lax = JwtApp::default();
    let strict = JwtApp {
        check_exp: true,
        ..JwtApp::default()
    };
    vec![
        f(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Medium, Band::Firm))),
            jwt_cookie_get(),
            jwt_app(lax),
        )
        .evidence(Evidence::ProbeTxn),
        f(
            "twin",
            Case::Twin,
            Expect::Quiet,
            jwt_cookie_get(),
            jwt_app(strict),
        ),
        f(
            "trap_public_page",
            Case::Trap("public-page"),
            Expect::Quiet,
            jwt_cookie_get(),
            jwt_app(JwtApp {
                public: true,
                ..strict
            }),
        ),
        f(
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            jwt_cookie_get(),
            jwt_app(JwtApp {
                dynamic: true,
                ..strict
            }),
        ),
        // Expiry ignored but the signature verified: the moved `exp`
        // breaks the signature, so the 401 says nothing about expiry. Not
        // claimed (plan Q7): quiet.
        f(
            "trap_verified_signature",
            Case::Trap("verified-signature"),
            Expect::Quiet,
            jwt_cookie_get(),
            jwt_app(JwtApp {
                verify_sig: true,
                ..lax
            }),
        ),
        f(
            "var_bearer",
            Case::Variant("header"),
            Expect::Fire(None),
            jwt_bearer_get(),
            jwt_app(lax),
        ),
        f(
            "var_dynamic",
            Case::Variant("dynamic"),
            Expect::Fire(None),
            jwt_cookie_get(),
            jwt_app(JwtApp {
                dynamic: true,
                ..lax
            }),
        ),
    ]
}

// --- XML external resolution ---------------------------------------------------------

const XER: &str = "xml-external-resolution";
const XML_PATH: &str = "/api/1/orders/import";
const ORDER_XML: &str =
    r#"<?xml version="1.0" encoding="UTF-8"?><order id="7"><item>book</item><qty>2</qty></order>"#;
const SOAP_XML: &str = r#"<?xml version="1.0"?><soap:Envelope xmlns:soap="http://www.w3.org/2003/05/soap-envelope"><soap:Body><GetPrice><Item>Apple</Item></GetPrice></soap:Body></soap:Envelope>"#;

#[derive(Clone, Copy)]
enum XmlParser {
    /// Resolves an external DTD / entity: fetches the label it names.
    Resolves,
    /// Refuses any document with a DTD (400).
    RefusesDtd,
    /// Parses with DTDs ignored and echoes the document back.
    Echo,
}

fn xml_app(mode: XmlParser) -> AppFactory {
    app(move |req: &Req, ctx: &Ctx| {
        let body = String::from_utf8_lossy(&req.body).into_owned();
        let has_dtd = body.contains("<!DOCTYPE") || body.contains("<!ENTITY");
        match mode {
            XmlParser::Resolves => {
                if has_dtd && body.contains(OAST_DOMAIN) {
                    ctx.oast_react(req);
                }
                Reply::ok("<result>imported 1 order</result>").ctype("application/xml")
            }
            XmlParser::RefusesDtd if has_dtd => {
                Reply::new(400, "<error>DTDs are not allowed</error>").ctype("application/xml")
            }
            XmlParser::RefusesDtd => {
                Reply::ok("<result>imported 1 order</result>").ctype("application/xml")
            }
            XmlParser::Echo => {
                Reply::ok(format!("<received>{body}</received>")).ctype("application/xml")
            }
        }
    })
}

fn xml_post(ctype: &str, body: &str) -> String {
    with_body("POST", XML_PATH, ctype, body, &[])
}

fn xml_external() -> Vec<Fixture> {
    let f = |slug, case, expect, request: String, app: AppFactory| {
        Fixture::new(XER, slug, case, expect, request, "^body.xml.prolog", app)
            .oast(OastMode::Prompt(BOTH))
            .patch(ANY_OAST_WAIT, "oast_wait_secs = 1")
    };
    vec![
        f(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Certain))),
            xml_post("application/xml", ORDER_XML),
            xml_app(XmlParser::Resolves),
        )
        .evidence(Evidence::Oast),
        // A callback miss is never "safe": inconclusive, no issue.
        f(
            "twin",
            Case::Twin,
            Expect::NoIssue,
            xml_post("application/xml", ORDER_XML),
            xml_app(XmlParser::RefusesDtd),
        ),
        // The label comes back in the response; nothing resolved it.
        f(
            "trap_echo",
            Case::Trap("echo"),
            Expect::NoIssue,
            xml_post("application/xml", ORDER_XML),
            xml_app(XmlParser::Echo),
        ),
        f(
            "trap_other_id",
            Case::Trap("other-id"),
            Expect::NoIssue,
            xml_post("application/xml", ORDER_XML),
            xml_app(XmlParser::Resolves),
        )
        .oast(OastMode::OtherId),
        f(
            "var_soap",
            Case::Variant("soap"),
            Expect::Fire(None),
            xml_post("application/soap+xml; charset=utf-8", SOAP_XML),
            xml_app(XmlParser::Resolves),
        ),
        f(
            "var_plus_xml",
            Case::Variant("content-type"),
            Expect::Fire(None),
            xml_post("application/vnd.hexe.order+xml", ORDER_XML),
            xml_app(XmlParser::Resolves),
        ),
        f(
            "var_no_declaration",
            Case::Variant("no-declaration"),
            Expect::Fire(None),
            xml_post("text/xml", r#"<order id="7"><item>book</item></order>"#),
            xml_app(XmlParser::Resolves),
        ),
    ]
}

// --- GraphQL -------------------------------------------------------------------------

const GQL_PATH: &str = "/api/1/graphql";
const GQL_DOC: &str = "query Q { user(id: 5) { name } }";
const GQL_DATA: &str = r#"{"data":{"user":{"name":"alice"}}}"#;

fn gql_post(doc: &str) -> String {
    let body = serde_json::json!({ "query": doc, "variables": {} }).to_string();
    post_json(GQL_PATH, &body, &[])
}

fn gql_get(doc: &str) -> String {
    let q: String = doc
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    get(&format!("{GQL_PATH}?query={q}"), &[])
}

/// The GraphQL document of a request (JSON `query`, `?query=`).
fn gql_doc(req: &Req) -> String {
    req.json("query")
        .or_else(|| req.query("query"))
        .unwrap_or_default()
}

/// Field names starting with `hexe` (the unknown fields a probe names).
fn hexe_fields(doc: &str) -> Vec<String> {
    let re = regex::Regex::new(r"\b(hexe[A-Za-z0-9_]*)").unwrap();
    re.captures_iter(doc).map(|c| c[1].to_owned()).collect()
}

/// `alias: field(` / `alias: field {` pairs of a document.
fn aliases(doc: &str) -> Vec<String> {
    let re =
        regex::Regex::new(r"([A-Za-z_][A-Za-z0-9_]*)\s*:\s*[A-Za-z_][A-Za-z0-9_]*\s*[({]").unwrap();
    re.captures_iter(doc).map(|c| c[1].to_owned()).collect()
}

#[derive(Clone, Copy, Default)]
struct GqlApp {
    /// Answers `__schema`.
    introspection: bool,
    /// "Did you mean …" in unknown-field errors.
    suggestions: bool,
    /// The largest alias count answered (0: unlimited).
    alias_limit: usize,
    /// Ignores the document: the same data for everything.
    canned: bool,
    /// Every response carries a help text naming introspection and
    /// suggestions (the quoted-error trap).
    help_text: bool,
    /// Per-response junk.
    dynamic: bool,
}

fn gql_app(o: GqlApp) -> AppFactory {
    app(move |req: &Req, ctx: &Ctx| {
        let doc = gql_doc(req);
        let mut out = if o.canned {
            GQL_DATA.to_owned()
        } else if doc.contains("__schema") {
            if o.introspection {
                r#"{"data":{"__schema":{"queryType":{"name":"Query"},"types":[{"name":"Query"},{"name":"User"}]}}}"#.to_owned()
            } else {
                r#"{"errors":[{"message":"GraphQL introspection is not allowed"}]}"#.to_owned()
            }
        } else if let Some(field) = hexe_fields(&doc).first() {
            let hint = if o.suggestions {
                " Did you mean \\\"user\\\"?"
            } else {
                ""
            };
            format!(
                r#"{{"errors":[{{"message":"Cannot query field \"{field}\" on type \"Query\".{hint}"}}]}}"#
            )
        } else {
            let names = aliases(&doc);
            if names.len() > 1 {
                if o.alias_limit > 0 && names.len() > o.alias_limit {
                    format!(
                        r#"{{"errors":[{{"message":"Too many aliases in one request (max {})"}}]}}"#,
                        o.alias_limit
                    )
                } else {
                    let members: Vec<String> = names
                        .iter()
                        .map(|a| format!(r#""{a}":{{"ok":false}}"#))
                        .collect();
                    format!(r#"{{"data":{{{}}}}}"#, members.join(","))
                }
            } else {
                GQL_DATA.to_owned()
            }
        };
        if o.help_text || o.dynamic {
            let mut extra = Vec::new();
            if o.help_text {
                extra.push(
                    r#""help":"Introspection (__schema queryType) is disabled. Did you mean the docs at /docs?""#
                        .to_owned(),
                );
            }
            if o.dynamic {
                extra.push(format!(
                    r#""requestId":"{}","ts":{}"#,
                    ctx.token(),
                    ctx.seq.load(std::sync::atomic::Ordering::SeqCst)
                ));
            }
            // Splice the extras in as an `extensions` member.
            if let Some(stripped) = out.strip_suffix('}') {
                out = format!(r#"{stripped},"extensions":{{{}}}}}"#, extra.join(","));
            }
        }
        Reply::ok(out).ctype("application/json")
    })
}

const GIE: &str = "graphql-introspection-enabled";

fn graphql_introspection() -> Vec<Fixture> {
    let f = |slug, case, expect, request: String, app: AppFactory| {
        Fixture::new(GIE, slug, case, expect, request, "query", app)
    };
    let open = GqlApp {
        introspection: true,
        ..GqlApp::default()
    };
    vec![
        f(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Info, Band::Certain))),
            gql_post(GQL_DOC),
            gql_app(open),
        )
        .evidence(Evidence::Span("queryType")),
        f(
            "twin",
            Case::Twin,
            Expect::Quiet,
            gql_post(GQL_DOC),
            gql_app(GqlApp::default()),
        ),
        f(
            "trap_help_text",
            Case::Trap("quoted-error"),
            Expect::Quiet,
            gql_post(GQL_DOC),
            gql_app(GqlApp {
                help_text: true,
                ..GqlApp::default()
            }),
        ),
        f(
            "trap_canned",
            Case::Trap("canned"),
            Expect::Quiet,
            gql_post(GQL_DOC),
            gql_app(GqlApp {
                canned: true,
                ..GqlApp::default()
            }),
        ),
        f(
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            gql_post(GQL_DOC),
            gql_app(GqlApp {
                dynamic: true,
                ..GqlApp::default()
            }),
        ),
        f(
            "var_get",
            Case::Variant("content-type"),
            Expect::Fire(None),
            gql_get(GQL_DOC),
            gql_app(open),
        ),
        f(
            "var_dynamic",
            Case::Variant("dynamic"),
            Expect::Fire(None),
            gql_post(GQL_DOC),
            gql_app(GqlApp {
                dynamic: true,
                ..open
            }),
        ),
    ]
}

const GFS: &str = "graphql-field-suggestions";

fn graphql_suggestions() -> Vec<Fixture> {
    let f = |slug, case, expect, request: String, app: AppFactory| {
        Fixture::new(GFS, slug, case, expect, request, "query", app)
    };
    let suggests = GqlApp {
        suggestions: true,
        ..GqlApp::default()
    };
    vec![
        f(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Info, Band::Certain))),
            gql_post(GQL_DOC),
            gql_app(suggests),
        )
        .evidence(Evidence::Span("Did you mean")),
        f(
            "twin",
            Case::Twin,
            Expect::Quiet,
            gql_post(GQL_DOC),
            gql_app(GqlApp::default()),
        ),
        // "Did you mean" is on every page (a help text): not news.
        f(
            "trap_help_text",
            Case::Trap("quoted-error"),
            Expect::Quiet,
            gql_post(GQL_DOC),
            gql_app(GqlApp {
                help_text: true,
                ..GqlApp::default()
            }),
        ),
        f(
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            gql_post(GQL_DOC),
            gql_app(GqlApp {
                dynamic: true,
                ..GqlApp::default()
            }),
        ),
        f(
            "var_get",
            Case::Variant("content-type"),
            Expect::Fire(None),
            gql_get(GQL_DOC),
            gql_app(suggests),
        ),
        f(
            "var_help_text",
            Case::Variant("baseline-text"),
            Expect::Fire(None),
            gql_post(GQL_DOC),
            gql_app(GqlApp {
                help_text: true,
                ..suggests
            }),
        ),
    ]
}

const GAB: &str = "graphql-alias-batching";

fn graphql_batching() -> Vec<Fixture> {
    let f = |slug, case, expect, request: String, app: AppFactory| {
        Fixture::new(GAB, slug, case, expect, request, "query", app)
    };
    let unlimited = GqlApp::default();
    let limited = GqlApp {
        alias_limit: 3,
        ..GqlApp::default()
    };
    vec![
        f(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Low, Band::Firm))),
            gql_post(GQL_DOC),
            gql_app(unlimited),
        )
        .evidence(Evidence::ProbeTxn),
        f(
            "twin",
            Case::Twin,
            Expect::Quiet,
            gql_post(GQL_DOC),
            gql_app(limited),
        ),
        // The same data for any document: no alias was answered.
        f(
            "trap_canned",
            Case::Trap("canned"),
            Expect::Quiet,
            gql_post(GQL_DOC),
            gql_app(GqlApp {
                canned: true,
                ..GqlApp::default()
            }),
        ),
        f(
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            gql_post(GQL_DOC),
            gql_app(GqlApp {
                dynamic: true,
                ..limited
            }),
        ),
        f(
            "var_get",
            Case::Variant("content-type"),
            Expect::Fire(None),
            gql_get(GQL_DOC),
            gql_app(unlimited),
        ),
        f(
            "var_dynamic",
            Case::Variant("dynamic"),
            Expect::Fire(None),
            gql_post(GQL_DOC),
            gql_app(GqlApp {
                dynamic: true,
                ..unlimited
            }),
        ),
    ]
}

// --- multipart uploads -------------------------------------------------------------

const UPLOAD: &str = "/api/1/avatar";
const BOUNDARY: &str = "hexeBoundary7";

fn upload_request() -> String {
    let body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\nhello\r\n\
         --{BOUNDARY}\r\nContent-Disposition: form-data; name=\"avatar\"; filename=\"me.png\"\r\n\
         Content-Type: image/png\r\n\r\nhexe-image-bytes\r\n--{BOUNDARY}--\r\n"
    );
    with_body(
        "POST",
        UPLOAD,
        &format!("multipart/form-data; boundary={BOUNDARY}"),
        &body,
        &["Cookie: session=hexeS3ss10n"],
    )
}

/// `(filename, content type)` of the `avatar` part, as sent.
fn avatar_meta(req: &Req) -> (String, String) {
    let text = String::from_utf8_lossy(&req.body).into_owned();
    let Some(part) = text
        .split(&format!("--{BOUNDARY}"))
        .find(|p| p.contains("name=\"avatar\""))
    else {
        return (String::new(), String::new());
    };
    let head = part.split("\r\n\r\n").next().unwrap_or_default();
    let filename = regex::Regex::new(r#"filename="((?:[^"\\]|\\.)*)""#)
        .unwrap()
        .captures(head)
        .map(|c| c[1].replace("\\\"", "\""))
        .unwrap_or_default();
    let ctype = head
        .split("\r\n")
        .find_map(|l| {
            l.split_once(':')
                .filter(|(n, _)| n.trim().eq_ignore_ascii_case("content-type"))
                .map(|(_, v)| v.trim().to_owned())
        })
        .unwrap_or_default();
    (filename, ctype)
}

#[derive(Clone, Copy)]
enum Store {
    /// Echoes the filename and the declared type.
    AsDeclared,
    /// Stores under its own name and the sniffed type.
    Renamed,
    /// Refuses anything but the image types it sniffs (415).
    RefusesType,
    /// Echoes the filename HTML-entity encoded, type sniffed.
    EncodedName,
    /// Echoes as JSON (the content-type variant).
    Json,
}

fn upload_app(mode: Store, dynamic: bool) -> AppFactory {
    app(move |req: &Req, ctx: &Ctx| {
        let (name, ctype) = avatar_meta(req);
        let (status, text) = match mode {
            Store::AsDeclared => (200, format!("<p>Uploaded {name} ({ctype})</p>")),
            Store::Renamed => (200, "<p>Uploaded file-7f3a.png (image/png)</p>".to_owned()),
            Store::RefusesType if ctype != "image/png" => {
                (415, "<p>Unsupported file type</p>".to_owned())
            }
            Store::RefusesType => (200, "<p>Uploaded file-7f3a.png (image/png)</p>".to_owned()),
            Store::EncodedName => (
                200,
                format!(
                    "<p>Uploaded {} (image/png)</p>",
                    crate::req::html_encode(&name)
                ),
            ),
            Store::Json => {
                let v = serde_json::json!({ "stored": name, "type": ctype }).to_string();
                return Reply::ok(v).ctype("application/json");
            }
        };
        let body = if dynamic {
            dynamic_page(ctx, &text)
        } else {
            format!("<html><body>{text}</body></html>")
        };
        Reply::new(status, body)
    })
}

const UFR: &str = "upload-filename-reflection";

fn upload_filename() -> Vec<Fixture> {
    let f = |slug, case, expect, app: AppFactory| {
        Fixture::new(
            UFR,
            slug,
            case,
            expect,
            upload_request(),
            "^body.multipart.filename#avatar",
            app,
        )
    };
    vec![
        f(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Low, Band::Firm))),
            upload_app(Store::AsDeclared, false),
        )
        .evidence(Evidence::ProbeTxn),
        f(
            "twin",
            Case::Twin,
            Expect::Quiet,
            upload_app(Store::Renamed, false),
        ),
        f(
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            upload_app(Store::Renamed, true),
        ),
        f(
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            random_500(upload_app(Store::Renamed, false)),
        ),
        Fixture::na(
            UFR,
            "trap_encoded",
            Case::Trap("encoded"),
            "the check reports an echo of the filename marker; an alphanumeric marker is unchanged by encoding (reflection-context's job)",
        ),
        f(
            "var_json",
            Case::Variant("content-type"),
            Expect::Fire(None),
            upload_app(Store::Json, false),
        ),
        f(
            "var_dynamic",
            Case::Variant("dynamic"),
            Expect::Fire(None),
            upload_app(Store::AsDeclared, true),
        ),
        f(
            "var_encoded_name",
            Case::Variant("encoded"),
            Expect::Fire(None),
            upload_app(Store::EncodedName, false),
        ),
    ]
}

const UTT: &str = "upload-type-trust";

fn upload_type() -> Vec<Fixture> {
    let f = |slug, case, expect, app: AppFactory| {
        Fixture::new(
            UTT,
            slug,
            case,
            expect,
            upload_request(),
            "^body.multipart.type#avatar",
            app,
        )
    };
    vec![
        f(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Info, Band::Tentative))),
            upload_app(Store::AsDeclared, false),
        )
        .evidence(Evidence::ProbeTxn),
        f(
            "twin",
            Case::Twin,
            Expect::Quiet,
            upload_app(Store::Renamed, false),
        ),
        f(
            "trap_refused",
            Case::Trap("refused"),
            Expect::Quiet,
            upload_app(Store::RefusesType, false),
        ),
        f(
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            upload_app(Store::Renamed, true),
        ),
        f(
            "var_json",
            Case::Variant("content-type"),
            Expect::Fire(None),
            upload_app(Store::Json, false),
        ),
        f(
            "var_dynamic",
            Case::Variant("dynamic"),
            Expect::Fire(None),
            upload_app(Store::AsDeclared, true),
        ),
    ]
}

// --- tests ---------------------------------------------------------------------------

macro_rules! sc7_mod {
    ($m:ident, $check:literal; $($slug:ident),* $(,)?) => {
        mod $m {
            crate::fixture_tests!($check; $($slug),*);
            crate::standard_tests!($check);
        }
    };
    (ignore $why:literal; $m:ident, $check:literal; $($slug:ident),* $(,)?) => {
        mod $m {
            crate::fixture_tests!(ignore $why; $check; $($slug),*);
            crate::standard_tests!(ignore $why; $check);
        }
    };
}

sc7_mod!(ignore "deferred: JWT checks not built in SC7 (plan §29)"; jwt_signature_tests, "jwt-signature-not-verified";
    tp, twin, trap_public_page, trap_dynamic, trap_random_500, var_bearer, var_dynamic);
sc7_mod!(ignore "deferred: JWT checks not built in SC7 (plan §29)"; jwt_expired_tests, "jwt-expired-accepted";
    tp, twin, trap_public_page, trap_dynamic, trap_verified_signature, var_bearer, var_dynamic);
sc7_mod!(xml_external_tests, "xml-external-resolution";
    tp, twin, trap_echo, trap_other_id, var_soap, var_plus_xml, var_no_declaration);
sc7_mod!(graphql_introspection_tests, "graphql-introspection-enabled";
    tp, twin, trap_help_text, trap_canned, trap_dynamic, var_get, var_dynamic);
sc7_mod!(graphql_suggestions_tests, "graphql-field-suggestions";
    tp, twin, trap_help_text, trap_dynamic, var_get, var_help_text);
sc7_mod!(graphql_batching_tests, "graphql-alias-batching";
    tp, twin, trap_canned, trap_dynamic, var_get, var_dynamic);
sc7_mod!(upload_filename_tests, "upload-filename-reflection";
    tp, twin, trap_dynamic, trap_random_500, var_json, var_dynamic, var_encoded_name);
sc7_mod!(upload_type_tests, "upload-type-trust";
    tp, twin, trap_refused, trap_dynamic, var_json, var_dynamic);

// --- extras: classes, budgets, where each check is offered ------------------------

#[test]
fn sc7_check_classes_and_caps() {
    let reg = CheckRegistry::builtin().unwrap();
    let missing: Vec<&str> = SC7_CHECKS
        .iter()
        .copied()
        .filter(|c| reg.get(c).is_none())
        .collect();
    assert!(missing.is_empty(), "unknown check: {missing:?}");
    for id in SC7_CHECKS {
        let c = reg.get(id).unwrap();
        assert_eq!(
            c.is_intrusive(),
            SC7_INTRUSIVE.contains(id),
            "{id}: class (plan §8: intrusive = stores a file or probes a rate limit)"
        );
        assert!(
            c.run_config().max_requests <= crate::fixture::budget(id),
            "{id}: max_requests {} over the stated budget {}",
            c.run_config().max_requests,
            crate::fixture::budget(id)
        );
        assert!(c.info().verify.is_some(), "{id}: no verify text");
        for p in c.payloads() {
            let p = String::from_utf8_lossy(p);
            assert!(
                !p.contains("file:") && !p.contains("/etc/") && !p.contains("passwd"),
                "{id}: payload `{p}` is no benign marker"
            );
        }
    }
    // The external-resolution check is judged out of band only.
    assert!(reg.get(XER).unwrap().has_callback());
}

/// The checks the built-in registry offers at `point` of `raw`.
fn offered(raw: &str, point: &str) -> Vec<String> {
    use hexe_core::http::HttpMessage;
    let reg = CheckRegistry::builtin().unwrap();
    let m = HttpMessage::request(raw.as_bytes().to_vec());
    let p = crate::fixture::find_point(&m, point)
        .unwrap_or_else(|| panic!("no insertion point `{point}`"));
    reg.checks_for_point(&p)
        .iter()
        .map(|c| c.id().to_owned())
        .collect()
}

/// The JWT checks are offered at claims, expiry only at `exp`, never at the
/// carrier (split from the test below: the JWT checks are deferred pending
/// the user, the others stand alone).
#[ignore = "deferred: JWT checks not built in SC7 (plan §29)"]
#[test]
fn jwt_checks_are_offered_at_claims() {
    let cookie = jwt_cookie_get();
    let at_sub = offered(&cookie, "^jwt.claim#sub");
    assert!(at_sub.contains(&JSV.to_owned()), "{at_sub:?}");
    assert!(
        !at_sub.contains(&JEA.to_owned()),
        "expiry only at `exp`: {at_sub:?}"
    );
    let at_exp = offered(&cookie, "^jwt.claim#exp");
    assert!(at_exp.contains(&JEA.to_owned()), "{at_exp:?}");
    // The token cookie itself (the carrier) is not a claim.
    let carrier = offered(&cookie, "token");
    assert!(
        !carrier.contains(&JSV.to_owned()) && !carrier.contains(&JEA.to_owned()),
        "{carrier:?}"
    );
}

/// The non-JWT SC7 checks are offered at their new points, and only there.
#[test]
fn sc7_checks_are_offered_where_they_apply() {
    let xml = xml_post("application/xml", ORDER_XML);
    assert_eq!(offered(&xml, "^body.xml.prolog"), [XER.to_owned()]);
    assert!(!offered(&xml, "^body.xml.text#item").contains(&XER.to_owned()));

    let gql = gql_post(GQL_DOC);
    let at_query = offered(&gql, "query");
    for id in [GIE, GFS, GAB] {
        assert!(at_query.contains(&id.to_owned()), "{id}: {at_query:?}");
    }
    // A GraphQL document check is never offered at an argument literal.
    let at_arg = offered(&gql, "^graphql.field#user.id");
    for id in [GIE, GFS, GAB] {
        assert!(!at_arg.contains(&id.to_owned()), "{id}: {at_arg:?}");
    }

    let up = upload_request();
    assert!(offered(&up, "^body.multipart.filename#avatar").contains(&UFR.to_owned()));
    assert!(offered(&up, "^body.multipart.type#avatar").contains(&UTT.to_owned()));
    assert!(!offered(&up, "^body.multipart.filename#avatar").contains(&UTT.to_owned()));
    // An ordinary query value gets none of them.
    let plain = offered(&get("/a?q=1", &[]), "q");
    for id in SC7_CHECKS {
        assert!(!plain.contains(&(*id).to_owned()), "{id} at a plain value");
    }
}

/// Every request the in-scope app saw.
fn logged(run: &Run) -> Vec<Req> {
    run.server.log.lock().unwrap().clone()
}

/// The JWT checks never send a token they minted: the signature segment of
/// every probe is the original one, byte for byte.
#[ignore = "deferred: JWT checks not built in SC7 (plan §29)"]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn jwt_probes_keep_the_signature() {
    for id in [JSV, JEA] {
        let f = crate::assert::fixture(id, "tp");
        let run = run_or_panic(&f, RunOpts::default()).await;
        let _ = report_of(&f, &run);
        let sig = good_token(CLAIMS).rsplit('.').next().unwrap().to_owned();
        let tokens: Vec<String> = logged(&run).iter().filter_map(token_of).collect();
        assert!(!tokens.is_empty(), "{id}: no request carried a token");
        for t in tokens {
            assert!(
                t.ends_with(&sig),
                "{id}: a probe re-signed or dropped the signature: {t}"
            );
        }
    }
}

/// The JWT precondition: a request without the token goes out (budget
/// + 1) and a 401 there is what lets the check judge.
#[ignore = "deferred: JWT checks not built in SC7 (plan §29)"]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn jwt_checks_send_one_request_without_the_token() {
    for id in [JSV, JEA] {
        let f = crate::assert::fixture(id, "tp");
        let run = run_or_panic(&f, RunOpts::default()).await;
        let report = report_of(&f, &run);
        let without = logged(&run)
            .iter()
            .filter(|r| token_of(r).is_none())
            .count();
        assert_eq!(
            without,
            1,
            "{id}: {} requests without the token ({})",
            without,
            describe(&report.verdict)
        );
    }
}

/// The external-resolution probe carries the label in a document shape,
/// never a local file reference.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn xml_probe_names_only_the_oracle_label() {
    let f = crate::assert::fixture(XER, "tp");
    let run = run_or_panic(&f, RunOpts::default()).await;
    let _ = report_of(&f, &run);
    let mut saw_label = false;
    for r in logged(&run) {
        let body = String::from_utf8_lossy(&r.body);
        assert!(
            !body.contains("file:") && !body.contains("/etc/") && !body.contains("expect:"),
            "a probe names a local resource: {body}"
        );
        saw_label |= body.contains(OAST_DOMAIN);
    }
    assert!(saw_label, "no probe carried an Oracle label");
}

// --- nested acceptance: value checks inside cookie=base64(json) --------------------

const PREFS_JSON: &str = r#"{"lang":"en","theme":"dark"}"#;

fn prefs_request() -> String {
    get(
        "/app/1/home",
        &[&format!(
            "Cookie: session=hexeS3ss10n; prefs={}",
            STANDARD.encode(PREFS_JSON)
        )],
    )
}

/// The `lang` value inside the base64 JSON `prefs` cookie, decoded.
fn prefs_lang(req: &Req) -> String {
    req.cookie("prefs")
        .and_then(|v| STANDARD.decode(percent_decode(&v)).ok())
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v["lang"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

const SQL_ERR: &str = "You have an error in your SQL syntax; check the manual that corresponds \
     to your MySQL server version for the right syntax to use near '' at line 1";

fn nested(check: &'static str, slug: &'static str, expect: Expect, app: AppFactory) -> Fixture {
    Fixture::new(
        check,
        slug,
        Case::Variant("nested-encoding"),
        expect,
        prefs_request(),
        "^cookie.value#prefs>lang",
        app,
    )
}

async fn nested_case(f: Fixture) {
    let run = run_or_panic(&f, RunOpts::default()).await;
    let report = report_of(&f, &run);
    crate::assert::assert_standing_bars(&f, &run, report);
    crate::assert::assert_expectation(&f, &run, report).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reflected_input_fires_inside_a_base64_json_cookie() {
    nested_case(nested(
        "reflected-input",
        "nested_tp",
        Expect::Fire(None),
        app(|req, _| {
            Reply::ok(format!(
                "<html><body><p>Language: {}</p></body></html>",
                prefs_lang(req)
            ))
        }),
    ))
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reflected_input_stays_quiet_inside_a_cookie_that_is_not_echoed() {
    nested_case(nested(
        "reflected-input",
        "nested_twin",
        Expect::Quiet,
        // Decoded and used, never echoed. A page keyed on the value's
        // *length* was a bad trap (17-char canary controls matched the
        // baseline mod 3, so only the payload changed the page and the
        // check's documented `diff` lead fired): this one answers a known
        // language one way and any other value another, the same for every
        // control and payload.
        app(|req, _| {
            let known = matches!(prefs_lang(req).as_str(), "en" | "de");
            Reply::ok(if known {
                "<html><body><p>Language set</p></body></html>"
            } else {
                "<html><body><p>Language reset to the default</p></body></html>"
            })
        }),
    ))
    .await;
}

/// The SQL sink errors on an unbalanced quote in the decoded value.
fn sql_sink(dialect_text: &'static str) -> AppFactory {
    app(move |req, _| {
        let v = prefs_lang(req);
        if v.contains('\'') || v.contains('"') || v.contains('\\') || v.contains(')') {
            Reply::new(
                500,
                format!("<html><body><p>{dialect_text}</p></body></html>"),
            )
        } else {
            Reply::ok("<html><body><p>Welcome back</p></body></html>")
        }
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn error_dialect_sql_fires_inside_a_base64_json_cookie() {
    nested_case(nested(
        "error-dialect-sql",
        "nested_tp",
        Expect::Fire(None),
        sql_sink(SQL_ERR),
    ))
    .await;
}

/// The XML sink errors on an unbalanced XML delimiter in the decoded value
/// (`<`, `&`, `]]>`: what error-dialect-xml sends; the SQL sink's quotes
/// never reach it; the first fixture wrongly used the SQL sink).
fn xml_sink() -> AppFactory {
    app(|req, _| {
        let v = prefs_lang(req);
        if v.contains('<') || v.contains('&') || v.contains("]]>") {
            Reply::new(
                500,
                "<html><body><p>XML parsing error: unclosed token at line 1, column 14 \
                 (lxml.etree.XMLSyntaxError)</p></body></html>"
                    .to_owned(),
            )
        } else {
            Reply::ok("<html><body><p>Welcome back</p></body></html>")
        }
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn error_dialect_xml_fires_inside_a_base64_json_cookie() {
    nested_case(nested(
        "error-dialect-xml",
        "nested_tp",
        Expect::Fire(None),
        xml_sink(),
    ))
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn error_dialect_sql_quiet_inside_a_cookie_that_escapes() {
    nested_case(nested(
        "error-dialect-sql",
        "nested_twin",
        Expect::Quiet,
        app(|req, _| {
            let n = prefs_lang(req).len() % 3;
            Reply::ok(format!(
                "<html><body><p>Welcome back ({n})</p></body></html>"
            ))
        }),
    ))
    .await;
}

/// The probe the server decodes is the payload, placed inside the JSON
/// and re-encoded: the cookie still decodes to JSON with `theme` intact.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nested_probes_keep_the_carrier_well_formed() {
    let f = nested(
        "reflected-input",
        "nested_shape",
        Expect::NoIssue,
        app(|req, _| Reply::ok(format!("<p>{}</p>", prefs_lang(req)))),
    );
    let run = run_or_panic(&f, RunOpts::default()).await;
    let _ = report_of(&f, &run);
    let log = logged(&run);
    assert!(log.len() > 1, "no probe sent");
    for r in log {
        let v = r
            .cookie("prefs")
            .and_then(|v| STANDARD.decode(percent_decode(&v)).ok())
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .unwrap_or_else(|| panic!("a probe broke the carrier: {:?}", r.cookie("prefs")));
        assert_eq!(v["theme"], "dark", "a probe changed a sibling value");
        assert_eq!(r.cookie("session").as_deref(), Some("hexeS3ss10n"));
    }
}
