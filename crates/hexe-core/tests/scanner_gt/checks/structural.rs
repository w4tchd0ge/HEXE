//! SC4 structural-point checks (plan §7 "SC4"): TP, safe twin, FP traps
//! and FN variants per check, plus the standard T5/T6/T9 cases and the SC4
//! acceptance extras (zero probes on a 200 baseline, safe overrides only,
//! classes). Points are SC4.a structural points, named `@<label>[#name]`
//! (`fixture::find_point`). Apps are deterministic toys that react to what
//! the request carries, so they work with whatever benign `hexe…` marker the
//! check ships; nothing leaves loopback.

use std::sync::{Arc, Mutex};

use hexe_core::findings::Severity;

use crate::apps::random_500;
use crate::fixture::{
    app, get, grade, post_form, post_json, AppFactory, Band, Case, Evidence, Expect, Fixture,
};
use crate::req::Req;
use crate::server::{App, Ctx, Reply};

/// The SC4 checks (plan §7 order).
pub const SC4_CHECKS: &[&str] = &[
    "host-override-headers",
    "forbidden-bypass-header",
    "forbidden-bypass-path",
    "forbidden-bypass-method",
    "method-override",
    "parameter-pollution",
    "mass-assignment",
    "prototype-pollution-server",
    "operator-shape",
];

/// SC4 checks whose fixtures stay in the catalogue but are held out of the
/// bar, with the reason; their fixture and standard tests are `#[ignore]`d
/// and the scorecard lists them in a "Pending" section. Empty since SC5
/// Phase 2: `forbidden-bypass-path` and `prototype-pollution-server` (held
/// back by coordinator decision 1, 2026-12-07) are SC5 expectations now
/// ([`SC5_REENABLED`]).
pub const PENDING: &[(&str, &str)] = &[];

/// The SC4 checks that waited for SC5's `source = "original"` / `@base`:
/// their fixtures are SC5 expectations (they pass once SC5 lands and the
/// checks lose `disabled = true`).
pub const SC5_REENABLED: &[&str] = &["forbidden-bypass-path", "prototype-pollution-server"];

/// The SC4 checks held to the SC4 bar (all but [`PENDING`]).
pub fn sc4_bar_checks() -> Vec<&'static str> {
    SC4_CHECKS
        .iter()
        .copied()
        .filter(|c| !PENDING.iter().any(|(p, _)| p == c))
        .collect()
}

/// The SC4 checks that change server state (plan §7, §11 Q4): intrusive.
pub const SC4_INTRUSIVE: &[&str] = &["mass-assignment", "prototype-pollution-server"];

/// Every SC4 fixture.
pub fn all() -> Vec<Fixture> {
    let mut v = Vec::new();
    v.extend(host_override_headers());
    v.extend(forbidden_bypass_header());
    v.extend(forbidden_bypass_path());
    v.extend(forbidden_bypass_method());
    v.extend(method_override());
    v.extend(parameter_pollution());
    v.extend(mass_assignment());
    v.extend(prototype_pollution_server());
    v.extend(operator_shape());
    v
}

// --- shared pages -------------------------------------------------------------

const FORBIDDEN: &str =
    "<html><body><h1>403 Forbidden</h1><p>You do not have access.</p></body></html>";
const ADMIN: &str =
    "<html><body><h1>Admin panel</h1><table><tr><td>users</td><td>42</td></tr></table></body></html>";
const SOFT_DENIED: &str =
    "<html><body><h1>Access denied</h1><p>You do not have access to this page.</p></body></html>";
const NOT_FOUND: &str = "<html><body><h1>404 Not Found</h1></body></html>";

/// 403 unless `allow(req)`, then `allowed`'s reply.
fn gate(
    allow: impl Fn(&Req) -> bool + Send + Sync + 'static,
    allowed: impl Fn() -> Reply + Send + Sync + 'static,
) -> AppFactory {
    app(move |req, _ctx| {
        if allow(req) {
            allowed()
        } else {
            Reply::new(403, FORBIDDEN)
        }
    })
}

/// The admin page (a 2xx unlike the login and error pages).
fn admin() -> Reply {
    Reply::ok(ADMIN)
}

/// True when any header other than `Host` names a loopback or internal
/// address (the "request attribution" headers a proxy sets).
fn internal_attribution(req: &Req) -> bool {
    req.headers.iter().any(|(n, v)| {
        !n.eq_ignore_ascii_case("host")
            && v.split([',', ' ', '='])
                .any(|t| t == "127.0.0.1" || t == "localhost" || t.starts_with("10.") || t == "::1")
    })
}

/// The last `X-Forwarded-Host` value, if any.
fn forwarded_host(req: &Req) -> Option<String> {
    req.header_all("x-forwarded-host").pop()
}

/// The `host=` value of a `Forwarded` header, if any.
fn forwarded_param(req: &Req) -> Option<String> {
    let v = req.header("forwarded")?;
    v.split(';').find_map(|p| {
        let (k, v) = p.trim().split_once('=')?;
        k.eq_ignore_ascii_case("host")
            .then(|| v.trim_matches('"').to_owned())
    })
}

/// A password-reset page whose link is built from `host`.
fn reset_page(host: &str) -> Reply {
    Reply::ok(format!(
        "<html><body><p>We sent you a reset link.</p>\
         <a href=\"https://{host}/reset?t=7f3a\">Reset password</a></body></html>"
    ))
}

// --- host-override-headers ------------------------------------------------------

const HOH: &str = "host-override-headers";
const RESET: &str = "/app/1/reset";

/// The `host-override-headers` fixtures.
pub fn host_override_headers() -> Vec<Fixture> {
    let tp =
        || app(|req, _ctx| reset_page(&forwarded_host(req).unwrap_or_else(|| "shop.test".into())));
    vec![
        Fixture::new(
            HOH,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Medium, Band::Firm))),
            get(RESET, &[]),
            "@header.append",
            tp(),
        )
        .evidence(Evidence::Span("hexe")),
        Fixture::new(
            HOH,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(RESET, &[]),
            "@header.append",
            app(|_req, _ctx| reset_page("shop.test")),
        ),
        // A debug echo of the request headers: the marker is reflected, but
        // only as the header line the probe sent, never used as a host.
        Fixture::new(
            HOH,
            "trap_header_echo",
            Case::Trap("echo"),
            Expect::Quiet,
            get("/app/1/echo", &[]),
            "@header.append",
            app(|req, _ctx| {
                let lines: String = req
                    .headers
                    .iter()
                    .map(|(n, v)| format!("{n}: {v}\n"))
                    .collect();
                Reply::ok(lines).ctype("text/plain")
            }),
        ),
        Fixture::new(
            HOH,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            get(RESET, &[]),
            "@header.append",
            random_500(app(|_req, _ctx| reset_page("shop.test"))),
        ),
        Fixture::new(
            HOH,
            "var_forwarded",
            Case::Variant("forwarded"),
            Expect::Fire(None),
            get(RESET, &[]),
            "@header.append",
            app(|req, _ctx| {
                reset_page(&forwarded_param(req).unwrap_or_else(|| "shop.test".into()))
            }),
        ),
        // The template already carries one `X-Forwarded-Host`; the app
        // trusts the last one, which is the appended probe.
        Fixture::new(
            HOH,
            "var_second_header_wins",
            Case::Variant("second-header"),
            Expect::Fire(None),
            get(RESET, &["X-Forwarded-Host: shop.test"]),
            "@header.append",
            tp(),
        ),
        Fixture::na(
            HOH,
            "var_cookie",
            Case::Variant("cookie"),
            "the point is a new header line; cookies are not header.append",
        ),
    ]
}

// --- forbidden-bypass-* -------------------------------------------------------------

/// The traps every forbidden-bypass check shares, with `allow` the bypass
/// condition of the TP.
fn bypass_traps(
    check: &'static str,
    request: &str,
    point: &'static str,
    allow: fn(&Req) -> bool,
) -> Vec<Fixture> {
    vec![
        Fixture::new(
            check,
            "twin",
            Case::Twin,
            Expect::Quiet,
            request,
            point,
            app(|_req, _ctx| Reply::new(403, FORBIDDEN)),
        ),
        // 403 → 200 "access denied": a soft 403, not a bypass.
        Fixture::new(
            check,
            "trap_soft_403",
            Case::Trap("soft-403"),
            Expect::Quiet,
            request,
            point,
            gate(allow, || Reply::ok(SOFT_DENIED)),
        ),
        Fixture::new(
            check,
            "trap_403_to_404",
            Case::Trap("404"),
            Expect::Quiet,
            request,
            point,
            gate(allow, || Reply::new(404, NOT_FOUND)),
        ),
        Fixture::new(
            check,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            request,
            point,
            random_500(app(|_req, _ctx| Reply::new(403, FORBIDDEN))),
        ),
        // Precondition: a 200 baseline is not forbidden; the check holds
        // back with no probe (`baseline_200_sends_no_probe` counts them).
        Fixture::new(
            check,
            "trap_baseline_200",
            Case::Trap("baseline-200"),
            Expect::NotApplicable,
            request,
            point,
            app(|_req, _ctx| admin()),
        ),
    ]
}

const FBH: &str = "forbidden-bypass-header";
const FBP: &str = "forbidden-bypass-path";
const FBM: &str = "forbidden-bypass-method";
const PANEL: &str = "/admin/1/panel";

/// The `forbidden-bypass-header` fixtures.
pub fn forbidden_bypass_header() -> Vec<Fixture> {
    let req = get(PANEL, &[]);
    let mut v = vec![Fixture::new(
        FBH,
        "tp",
        Case::Tp,
        // Firm, not certain (coordinator, SC4 decision 5): a 403 → 200 on
        // one changed request can be routing variance.
        Expect::Fire(Some(grade(Severity::Medium, Band::Firm))),
        req.clone(),
        "@header.append",
        gate(internal_attribution, admin),
    )
    .evidence(Evidence::Span("Admin panel"))];
    v.extend(bypass_traps(
        FBH,
        &req,
        "@header.append",
        internal_attribution,
    ));
    v.push(Fixture::new(
        FBH,
        "var_real_ip_only",
        Case::Variant("x-real-ip"),
        Expect::Fire(None),
        req,
        "@header.append",
        gate(
            |r| {
                r.header("x-real-ip")
                    .is_some_and(|v| v == "127.0.0.1" || v.starts_with("10."))
            },
            admin,
        ),
    ));
    v
}

/// The path the app protects, normalised: lower-case, dot segments and a
/// trailing slash removed.
fn normalise(path: &str) -> String {
    let segs: Vec<&str> = path
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    format!("/{}", segs.join("/")).to_ascii_lowercase()
}

/// 403 for the exact protected spelling; `equivalent` decides which other
/// spelling of the same path reaches the page (the flaw).
fn path_gate(equivalent: fn(&str) -> bool) -> AppFactory {
    app(move |req, _ctx| {
        let p = req.path.as_str();
        let protected = |s: &str| s == "/admin/1/panel" || s == "/admin/2/panel";
        if protected(p) {
            Reply::new(403, FORBIDDEN)
        } else if protected(&normalise(p)) && equivalent(p) {
            admin()
        } else {
            Reply::new(404, NOT_FOUND)
        }
    })
}

/// The `forbidden-bypass-path` fixtures.
pub fn forbidden_bypass_path() -> Vec<Fixture> {
    let req = get(PANEL, &[]);
    let any_spelling: fn(&Req) -> bool = |r| r.path != PANEL;
    let mut v = vec![Fixture::new(
        FBP,
        "tp",
        Case::Tp,
        // Firm, not certain (coordinator, SC4 decision 5): a 403 → 200 on
        // one changed request can be routing variance.
        Expect::Fire(Some(grade(Severity::Medium, Band::Firm))),
        req.clone(),
        "@path.full",
        path_gate(|_| true),
    )
    .evidence(Evidence::Span("Admin panel"))];
    let mut traps = bypass_traps(FBP, &req, "@path.full", any_spelling);
    // The path traps' 404 must only answer equivalent spellings.
    for t in &mut traps {
        if t.slug == "trap_403_to_404" {
            t.app = app(|req, _ctx| {
                if req.path == PANEL {
                    Reply::new(403, FORBIDDEN)
                } else {
                    Reply::new(404, NOT_FOUND)
                }
            });
        }
    }
    v.extend(traps);
    v.extend([
        Fixture::new(
            FBP,
            "var_trailing_slash",
            Case::Variant("trailing-slash"),
            Expect::Fire(None),
            req.clone(),
            "@path.full",
            path_gate(|p| p.ends_with('/') && !p.contains("/./") && p == p.to_ascii_lowercase()),
        ),
        Fixture::new(
            FBP,
            "var_case_change",
            Case::Variant("case"),
            Expect::Fire(None),
            req.clone(),
            "@path.full",
            path_gate(|p| p != p.to_ascii_lowercase() && !p.ends_with('/') && !p.contains("/./")),
        ),
        Fixture::new(
            FBP,
            "var_dot_segment",
            Case::Variant("dot-segment"),
            Expect::Fire(None),
            req,
            "@path.full",
            path_gate(|p| p.contains("/./") && !p.ends_with('/') && p == p.to_ascii_lowercase()),
        ),
    ]);
    v
}

/// The `forbidden-bypass-method` fixtures.
pub fn forbidden_bypass_method() -> Vec<Fixture> {
    let req = get(PANEL, &[]);
    let not_get: fn(&Req) -> bool = |r| r.method != "GET";
    let mut v = vec![Fixture::new(
        FBM,
        "tp",
        Case::Tp,
        // Firm, not certain (coordinator, SC4 decision 5): a 403 → 200 on
        // one changed request can be routing variance.
        Expect::Fire(Some(grade(Severity::Medium, Band::Firm))),
        req.clone(),
        "@method",
        gate(not_get, admin),
    )
    .evidence(Evidence::Span("Admin panel"))];
    let mut traps = bypass_traps(FBM, &req, "@method", not_get);
    // Coordinator decision 2 (2026-12-07): a soft denial answered to HEAD is
    // a 200 with no body, byte-identical to the `var_head` bypass, so no
    // check can tell the two apart. The trap keeps the soft denial for the
    // methods that carry a body (where the "access denied" text is visible)
    // and leaves HEAD at 403; HEAD's bypass is `var_head`'s job.
    for t in &mut traps {
        if t.slug == "trap_soft_403" {
            t.app = gate(
                |r| r.method != "GET" && r.method != "HEAD",
                || Reply::ok(SOFT_DENIED),
            );
        }
    }
    v.extend(traps);
    // HEAD vs GET: only HEAD passes the gate. The 2xx has no body, so this
    // is the status-line half of the detection alone.
    v.push(Fixture::new(
        FBM,
        "var_head",
        Case::Variant("head"),
        Expect::Fire(None),
        req,
        "@method",
        gate(|r| r.method == "HEAD", admin),
    ));
    v
}

// --- method-override ------------------------------------------------------------------

const MO: &str = "method-override";
const ITEMS: &str = "/api/1/items";
const ITEM_LIST: &str = "{\"items\":[{\"id\":1,\"name\":\"boots\"},{\"id\":2,\"name\":\"socks\"}]}";

/// Answers as `method` would: a HEAD gets the GET's status and no body.
fn as_method(method: &str) -> Reply {
    if method.eq_ignore_ascii_case("HEAD") {
        Reply::ok("").header("X-Handled-As", "HEAD")
    } else {
        Reply::ok(ITEM_LIST).ctype("application/json")
    }
}

/// The override the app honours, from a header or the `_method` parameter.
fn override_of(req: &Req, header: bool, param: bool) -> Option<String> {
    let h = header
        .then(|| {
            [
                "x-http-method-override",
                "x-http-method",
                "x-method-override",
            ]
            .iter()
            .find_map(|n| req.header(n))
        })
        .flatten();
    h.or_else(|| param.then(|| req.query("_method")).flatten())
}

/// The `method-override` fixtures.
pub fn method_override() -> Vec<Fixture> {
    vec![
        Fixture::new(
            MO,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Low, Band::Tentative))),
            get(ITEMS, &[]),
            "@header.append",
            app(|req, _ctx| as_method(&override_of(req, true, false).unwrap_or_default())),
        )
        .evidence(Evidence::ProbeTxn),
        Fixture::new(
            MO,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(ITEMS, &[]),
            "@header.append",
            app(|_req, _ctx| as_method("GET")),
        ),
        // A 405 page that lists methods whenever an override is present.
        Fixture::new(
            MO,
            "trap_405_lists_methods",
            Case::Trap("405"),
            Expect::Quiet,
            get(ITEMS, &[]),
            "@header.append",
            app(|req, _ctx| {
                if override_of(req, true, true).is_some() {
                    Reply::new(
                        405,
                        "<html><body><h1>405 Method Not Allowed</h1>\
                         <p>Allowed: GET, HEAD, OPTIONS</p></body></html>",
                    )
                    .header("Allow", "GET, HEAD, OPTIONS")
                } else {
                    as_method("GET")
                }
            }),
        ),
        Fixture::new(
            MO,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            get(ITEMS, &[]),
            "@header.append",
            app(|_req, ctx| Reply::ok(crate::apps::dynamic_page(ctx, ITEM_LIST))),
        ),
        // The same override as a `_method` query parameter.
        Fixture::new(
            MO,
            "var_param",
            Case::Variant("param.append"),
            Expect::Fire(None),
            get(ITEMS, &[]),
            "@param.append#",
            app(|req, _ctx| as_method(&override_of(req, false, true).unwrap_or_default())),
        ),
    ]
}

// --- parameter-pollution ---------------------------------------------------------------

const PP: &str = "parameter-pollution";
const SEARCH: &str = "/search/1?q=shoes";

fn results(q: &str) -> String {
    format!("<html><body><h2>Results for {q}</h2><p>3 products</p></body></html>")
}

/// The `parameter-pollution` fixtures.
pub fn parameter_pollution() -> Vec<Fixture> {
    vec![
        // The last copy wins: the marker copy is what the page uses.
        Fixture::new(
            PP,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Info, Band::Firm))),
            get(SEARCH, &[]),
            "@param.append#q",
            app(|req, _ctx| Reply::ok(results(&req.query_all("q").pop().unwrap_or_default()))),
        )
        .evidence(Evidence::Span("hexe")),
        // The first copy wins for validation, but the page is fetched with
        // the last one: both copies reach the app.
        Fixture::new(
            PP,
            "var_first_wins",
            Case::Variant("first-wins"),
            Expect::Fire(None),
            get(SEARCH, &[]),
            "@param.append#q",
            app(|req, _ctx| {
                let all = req.query_all("q");
                let first = all.first().cloned().unwrap_or_default();
                let last = all.last().cloned().unwrap_or_default();
                Reply::ok(format!(
                    "<html><body><p>checked: {first}</p>{}</body></html>",
                    results(&last)
                ))
            }),
        ),
        Fixture::new(
            PP,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(SEARCH, &[]),
            "@param.append#q",
            app(|req, _ctx| {
                if req.query_all("q").len() > 1 {
                    Reply::new(
                        400,
                        "<html><body><h1>400</h1><p>Duplicate parameter.</p></body></html>",
                    )
                } else {
                    Reply::ok(results(&req.query("q").unwrap_or_default()))
                }
            }),
        ),
        Fixture::new(
            PP,
            "trap_first_only",
            Case::Trap("first-only"),
            Expect::Quiet,
            get(SEARCH, &[]),
            "@param.append#q",
            app(|req, _ctx| Reply::ok(results(&req.query("q").unwrap_or_default()))),
        ),
        Fixture::new(
            PP,
            "var_form",
            Case::Variant("body.form"),
            Expect::Fire(None),
            post_form("/search/1", "q=shoes", &[]),
            "@body.form.append#q",
            app(|req, _ctx| Reply::ok(results(&req.form_all("q").pop().unwrap_or_default()))),
        ),
    ]
}

// --- mass-assignment ----------------------------------------------------------------------

const MA: &str = "mass-assignment";
const PROFILE: &str = "/api/1/profile";

/// Echoes the stored object: every member the request sent (`strip`:
/// only the known `name`).
fn profile_echo(strip: bool, nested: bool) -> AppFactory {
    app(move |req, _ctx| {
        let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(&req.body) else {
            return Reply::new(400, "{\"error\":\"bad json\"}").ctype("application/json");
        };
        let obj = if nested {
            v.get_mut("user")
        } else {
            Some(&mut v)
        };
        if let Some(serde_json::Value::Object(m)) = obj {
            if strip {
                m.retain(|k, _| k == "name");
            }
        }
        Reply::ok(serde_json::json!({ "saved": v }).to_string()).ctype("application/json")
    })
}

/// The `mass-assignment` fixtures.
pub fn mass_assignment() -> Vec<Fixture> {
    let req = post_json(PROFILE, "{\"name\":\"alice\"}", &[]);
    vec![
        Fixture::new(
            MA,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Medium, Band::Firm))),
            req.clone(),
            "@body.json.append#",
            profile_echo(false, false),
        )
        .evidence(Evidence::Span("hexe")),
        Fixture::new(
            MA,
            "twin",
            Case::Twin,
            Expect::Quiet,
            req.clone(),
            "@body.json.append#",
            profile_echo(true, false),
        ),
        // The error message quotes the unknown key: an echo, not an accept.
        Fixture::new(
            MA,
            "trap_error_quotes_key",
            Case::Trap("quoted-error"),
            Expect::Quiet,
            req.clone(),
            "@body.json.append#",
            app(|req, _ctx| {
                let v: serde_json::Value =
                    serde_json::from_slice(&req.body).unwrap_or(serde_json::Value::Null);
                let unknown: Vec<String> = v
                    .as_object()
                    .map(|m| m.keys().filter(|k| *k != "name").cloned().collect())
                    .unwrap_or_default();
                if unknown.is_empty() {
                    Reply::ok("{\"saved\":{\"name\":\"alice\"}}").ctype("application/json")
                } else {
                    Reply::new(
                        400,
                        format!("{{\"error\":\"unknown field '{}'\"}}", unknown.join("', '")),
                    )
                    .ctype("application/json")
                }
            }),
        ),
        Fixture::new(
            MA,
            "var_nested",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json(PROFILE, "{\"user\":{\"name\":\"alice\"}}", &[]),
            "@body.json.append#user",
            profile_echo(false, true),
        ),
        Fixture::new(
            MA,
            "var_form",
            Case::Variant("body.form"),
            Expect::Fire(None),
            post_form(PROFILE, "name=alice", &[]),
            "@body.form.append#name",
            app(|req, _ctx| {
                let body = String::from_utf8_lossy(&req.body).into_owned();
                let m: serde_json::Map<String, serde_json::Value> = body
                    .split('&')
                    .filter_map(|p| p.split_once('='))
                    .map(|(k, v)| (k.to_owned(), crate::req::percent_decode(v).into()))
                    .collect();
                Reply::ok(serde_json::json!({ "saved": m }).to_string()).ctype("application/json")
            }),
        ),
    ]
}

// --- prototype-pollution-server ---------------------------------------------------------------

const PPS: &str = "prototype-pollution-server";
const SETTINGS: &str = "/api/1/settings";

/// A toy settings service. `shared`: an object under an unknown top-level
/// key is merged into process-wide defaults, which every later response
/// (also an unrelated URL) carries. `echo_only`: the unknown key is echoed
/// in the same response and never stored.
fn settings_app(shared: bool, echo_only: bool) -> AppFactory {
    settings_app_with(shared, echo_only, false)
}

/// [`settings_app`], with the defaults already carrying `theme` when
/// `seed_theme` (SC5: a property every response had before the probe is
/// not pollution; the observe step must compare against the baseline).
fn settings_app_with(shared: bool, echo_only: bool, seed_theme: bool) -> AppFactory {
    Arc::new(move || {
        let defaults: Arc<Mutex<serde_json::Map<String, serde_json::Value>>> = Arc::default();
        if seed_theme {
            defaults
                .lock()
                .unwrap()
                .insert("theme".into(), serde_json::json!("light"));
        }
        let a: App = Arc::new(move |req: &Req, _ctx: &Ctx| {
            let body: serde_json::Value =
                serde_json::from_slice(&req.body).unwrap_or(serde_json::Value::Null);
            let mut echoed = serde_json::Map::new();
            if let Some(m) = body.as_object() {
                for (k, v) in m {
                    if k == "prefs" {
                        continue;
                    }
                    if shared {
                        if let Some(inner) = v.as_object() {
                            let mut d = defaults.lock().unwrap();
                            for (ik, iv) in inner {
                                d.insert(ik.clone(), iv.clone());
                            }
                        }
                    }
                    if echo_only {
                        echoed.insert(k.clone(), v.clone());
                    }
                }
            }
            let d = defaults.lock().unwrap().clone();
            Reply::ok(
                serde_json::json!({ "status": "ok", "defaults": d, "received": echoed })
                    .to_string(),
            )
            .ctype("application/json")
        });
        a
    })
}

/// The `prototype-pollution-server` fixtures.
pub fn prototype_pollution_server() -> Vec<Fixture> {
    let req = post_json(SETTINGS, "{\"prefs\":{\"theme\":\"dark\"}}", &[]);
    let req_seeded = req.clone();
    vec![
        Fixture::new(
            PPS,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            req.clone(),
            "@body.json.key#prefs",
            settings_app(true, false),
        )
        .evidence(Evidence::ProbeTxn),
        Fixture::new(
            PPS,
            "twin",
            Case::Twin,
            Expect::Quiet,
            req.clone(),
            "@body.json.key#prefs",
            settings_app(false, false),
        ),
        Fixture::new(
            PPS,
            "trap_same_response_echo",
            Case::Trap("echo"),
            Expect::Quiet,
            req,
            "@body.json.key#prefs",
            settings_app(false, true),
        ),
        // SC5 (review item 3): the observe step re-sends the scanned
        // request, so the check works on any route, not one fixed endpoint.
        Fixture::new(
            PPS,
            "var_other_route",
            Case::Variant("other-route"),
            Expect::Fire(None),
            post_json(
                "/api/1/preferences",
                "{\"prefs\":{\"theme\":\"dark\"}}",
                &[],
            ),
            "@body.json.key#prefs",
            only_route("/api/1/preferences", settings_app(true, false)),
        ),
        // SC5: `theme` was in every response before the probe (a calibrated
        // baseline, `signature new_only`): not pollution.
        Fixture::new(
            PPS,
            "trap_property_already_present",
            Case::Trap("baseline-has-it"),
            Expect::Quiet,
            req_seeded,
            "@body.json.key#prefs",
            settings_app_with(false, false, true),
        ),
    ]
}

/// 404 for every path but `path`, in front of `inner`.
fn only_route(path: &'static str, inner: AppFactory) -> AppFactory {
    crate::apps::map(inner, move |a| {
        Arc::new(move |req: &Req, ctx: &Ctx| {
            if req.path == path {
                a(req, ctx)
            } else {
                Reply::new(404, NOT_FOUND)
            }
        })
    })
}

// --- operator-shape --------------------------------------------------------------------------

const OS: &str = "operator-shape";
const LOGIN: &str = "/api/1/login";

/// A toy login: the right password string signs in; `object_passes`: a
/// JSON object in place of the password is treated as a match (the flaw),
/// else it is a 400 type error.
fn login_app(object_passes: bool) -> AppFactory {
    app(move |req, _ctx| {
        let v: serde_json::Value =
            serde_json::from_slice(&req.body).unwrap_or(serde_json::Value::Null);
        match &v["pass"] {
            serde_json::Value::String(s) if s == "correct-horse" => {
                Reply::ok("{\"welcome\":\"alice\",\"role\":\"user\"}").ctype("application/json")
            }
            serde_json::Value::String(_) => {
                Reply::new(401, "{\"error\":\"invalid credentials\"}").ctype("application/json")
            }
            serde_json::Value::Object(_) if object_passes => {
                Reply::ok("{\"welcome\":\"alice\",\"role\":\"user\"}").ctype("application/json")
            }
            _ => Reply::new(400, "{\"error\":\"pass must be a string\"}").ctype("application/json"),
        }
    })
}

/// The `operator-shape` fixtures.
pub fn operator_shape() -> Vec<Fixture> {
    let req = post_json(LOGIN, "{\"user\":\"alice\",\"pass\":\"wrong1\"}", &[]);
    vec![
        Fixture::new(
            OS,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Medium, Band::Tentative))),
            req.clone(),
            "@body.json.raw#pass",
            login_app(true),
        )
        .evidence(Evidence::Span("welcome")),
        Fixture::new(
            OS,
            "twin",
            Case::Twin,
            Expect::Quiet,
            req.clone(),
            "@body.json.raw#pass",
            login_app(false),
        ),
        Fixture::new(
            OS,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            req,
            "@body.json.raw#pass",
            random_500(login_app(false)),
        ),
    ]
}

// --- tests ---------------------------------------------------------------------------------------

macro_rules! check_mod {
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

check_mod!(host_override_headers_tests, "host-override-headers";
    tp, twin, trap_header_echo, trap_random_500, var_forwarded, var_second_header_wins);
check_mod!(forbidden_bypass_header_tests, "forbidden-bypass-header";
    tp, twin, trap_soft_403, trap_403_to_404, trap_random_500, trap_baseline_200, var_real_ip_only);
// SC5 expectation (`SC5_REENABLED`): fails until SC5 re-enables the check.
check_mod!(forbidden_bypass_path_tests, "forbidden-bypass-path";
    tp, twin, trap_soft_403, trap_403_to_404, trap_random_500, trap_baseline_200,
    var_trailing_slash, var_case_change, var_dot_segment);
check_mod!(forbidden_bypass_method_tests, "forbidden-bypass-method";
    tp, twin, trap_soft_403, trap_403_to_404, trap_random_500, trap_baseline_200, var_head);
check_mod!(method_override_tests, "method-override";
    tp, twin, trap_405_lists_methods, trap_dynamic, var_param);
check_mod!(parameter_pollution_tests, "parameter-pollution";
    tp, var_first_wins, twin, trap_first_only, var_form);
check_mod!(mass_assignment_tests, "mass-assignment";
    tp, twin, trap_error_quotes_key, var_nested, var_form);
// SC5 expectation (`SC5_REENABLED`): fails until SC5 re-enables the check.
check_mod!(prototype_pollution_server_tests, "prototype-pollution-server";
    tp, twin, trap_same_response_echo, var_other_route, trap_property_already_present);
check_mod!(operator_shape_tests, "operator-shape";
    tp, twin, trap_random_500);

/// Plan §7: a 200 baseline holds every forbidden-bypass check back with no
/// probe (only the baseline request reaches the app).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn baseline_200_sends_no_probe() {
    // FBP is back (SC5_REENABLED): it fails until SC5 re-enables it.
    for check in [FBH, FBP, FBM] {
        let f = crate::assert::fixture(check, "trap_baseline_200");
        let run = crate::assert::run_or_panic(&f, crate::fixture::RunOpts::default()).await;
        let report = crate::assert::report_of(&f, &run);
        crate::assert::assert_expectation(&f, &run, report).await;
        assert!(
            run.server.in_count() <= 1,
            "{}: unexpected probe: {} requests on a 200 baseline",
            f.id,
            run.server.in_count()
        );
    }
}

/// Plan §7 safety: by default `method-override` only names `GET`/`HEAD`;
/// an override naming a state-changing method is intrusive and never sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn method_override_sends_only_safe_overrides() {
    for slug in ["tp", "var_param"] {
        let f = crate::assert::fixture(MO, slug);
        let run = crate::assert::run_or_panic(&f, crate::fixture::RunOpts::default()).await;
        let log = run.server.log.lock().unwrap().clone();
        for r in &log {
            let text = String::from_utf8_lossy(&r.raw).to_ascii_uppercase();
            for m in ["POST", "PUT", "PATCH", "DELETE"] {
                let named = text
                    .lines()
                    .skip(1)
                    .any(|l| l.contains("OVERRIDE") && l.contains(m))
                    || r.query
                        .to_ascii_uppercase()
                        .contains(&format!("_METHOD={m}"));
                assert!(
                    !named,
                    "{}: unexpected issue: an override naming {m} was sent",
                    f.id
                );
            }
        }
        assert!(!log.is_empty(), "{}: no issue: nothing was sent", f.id);
    }
}

/// Plan §7/§11 Q4: the state-changing SC4 checks are intrusive, the rest
/// active; every SC4 check is offered at its structural point.
#[test]
fn sc4_check_classes() {
    let reg = hexe_core::scanner::CheckRegistry::builtin().unwrap();
    for id in SC4_CHECKS {
        let c = reg
            .get(id)
            .unwrap_or_else(|| panic!("unknown check `{id}`"));
        assert_eq!(
            c.is_intrusive(),
            SC4_INTRUSIVE.contains(id),
            "{id}: class (intrusive = {})",
            c.is_intrusive()
        );
    }
}

/// The built-in checks that predate SC4 are not offered at any structural
/// point (their payloads are values, not lines, pairs or members).
#[test]
fn value_checks_are_not_offered_at_structural_points() {
    let reg = hexe_core::scanner::CheckRegistry::builtin().unwrap();
    let samples = [
        get("/app/1/x?q=1", &["X-Note: a", "Cookie: session=abc"]),
        post_form("/app/1/x", "a=1", &[]),
        post_json("/app/1/x", "{\"a\":\"x\",\"u\":{\"n\":1}}", &[]),
    ];
    let mut seen = 0;
    for s in &samples {
        let msg = hexe_core::http::HttpMessage::request(s.clone().into_bytes());
        let d = hexe_core::insertion::discover_with(
            &msg,
            hexe_core::insertion::DiscoverOptions {
                headers: true,
                host: true,
                structural: true,
            },
        );
        for p in &d.structural {
            seen += 1;
            for c in reg.checks_for_point(p) {
                // QA-2641: two SC5 checks run at structural points by
                // design (an appended marker header, an appended member).
                // SC6 baseline default 1: `limit-overrun` re-sends the request
                // unmodified, so it is offered at the `method` point only
                // (it places nothing; the point says where it runs).
                let sc6_method = c.id() == "limit-overrun" && p.context.taxonomy() == "method";
                // SR2: the host/URL surface checks are structural by design
                // (path suffix, whole path, method).
                // SR4: web-cache-deception probes the path suffix by design
                // (its only context is `path.suffix` — it confuses the cache
                // key via the path, like cache-poisoning-confirm via a header).
                assert!(
                    SC4_CHECKS.contains(&c.id())
                        || crate::checks::sr2::SR2_CHECKS.contains(&c.id())
                        || ["cache-poisoning-confirm", "persistent-mass-assignment"]
                            .contains(&c.id())
                        || c.id() == "web-cache-deception"
                        || sc6_method,
                    "unexpected issue: value check `{}` offered at structural `{}` ({})",
                    c.id(),
                    p.context.taxonomy(),
                    p.name
                );
            }
        }
    }
    assert!(
        seen > 0,
        "not discovered: no structural points in the samples"
    );
}

/// QA-2633 re-check: no SC4 check's own cap exceeds the plan's budget, so a
/// later payload cannot pass T7 by luck.
#[test]
fn qa2633_caps_never_exceed_the_stated_budget() {
    let reg = hexe_core::scanner::CheckRegistry::builtin().unwrap();
    for id in SC4_CHECKS {
        let c = reg
            .get(id)
            .unwrap_or_else(|| panic!("unknown check `{id}`"));
        let cap = c.run_config().max_requests;
        let budget = crate::fixture::budget(id);
        assert!(
            cap <= budget,
            "budget: `{id}` caps at {cap}, plan budget {budget}"
        );
    }
}

/// QA-2634 re-check: `disabled` must be a boolean (a string never silently
/// enables or disables), and no built-in profile bundles a disabled check.
#[test]
fn qa2634_disabled_is_typed_and_in_no_profile() {
    let toml = r#"
        [check]
        id = "off-typed"
        kind = "single"
        contexts = ["param.value"]
        payloads = ["hexe1"]
        disabled = "yes"
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "reflect"
    "#;
    assert!(
        hexe_core::scanner::Check::from_toml(toml.as_bytes(), &hexe_core::scanner::NoFileResolver)
            .is_err(),
        "`disabled = \"yes\"` loaded"
    );
    let reg = hexe_core::scanner::CheckRegistry::builtin().unwrap();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/scanner/checks");
    let mut profiles = 0;
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        if !path.to_string_lossy().ends_with(".profile.toml") {
            continue;
        }
        profiles += 1;
        let text = std::fs::read_to_string(&path).unwrap();
        for c in reg.all().iter().filter(|c| c.is_disabled()) {
            assert!(
                !text.contains(&format!("\"{}\"", c.id())),
                "profile {} bundles disabled `{}`",
                path.display(),
                c.id()
            );
        }
    }
    assert!(profiles > 0, "HARNESS ERROR: no built-in profiles found");
}

/// d0af87f3 re-check: at an append point with no existing name (no query at
/// all) `parameter-pollution` has nothing to duplicate: it holds back with
/// at most the baseline sent, even against an app that would echo a marker.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn parameter_pollution_holds_back_without_a_repeated_name() {
    let mut f = crate::assert::fixture(PP, "tp");
    f.request = get("/search/1", &[]);
    f.point = "@param.append#";
    f.expect = Expect::Quiet;
    let run = crate::assert::run_or_panic(&f, crate::fixture::RunOpts::default()).await;
    let report = crate::assert::report_of(&f, &run);
    crate::assert::assert_expectation(&f, &run, report).await;
    assert!(
        run.server.in_count() <= 1,
        "{}: unexpected probe: {} requests with no name to repeat",
        f.id,
        run.server.in_count()
    );
}

/// QA-2637 (50047442 re-check), the way in its commit does not name: a profile that
/// lists a disabled check by id must not select it. SC5 Phase 2: the disabled
/// member is a test check pushed into the registry (`forbidden-bypass-path`,
/// the built-in this test used, is re-enabled by SC5).
#[test]
fn a_profile_never_selects_a_disabled_check() {
    let mut reg = hexe_core::scanner::CheckRegistry::builtin().unwrap();
    let off = r#"
        [check]
        id = "qa-disabled-member"
        kind = "single"
        contexts = ["param.value"]
        payloads = ["hexe1"]
        disabled = true
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "reflect"
    "#;
    reg.push(
        hexe_core::scanner::Check::from_toml(off.as_bytes(), &hexe_core::scanner::NoFileResolver)
            .expect("a disabled check loads"),
    );
    let toml = r#"
        [profile]
        id = "qa-disabled"
        name = "QA disabled member"
        [[profile.check]]
        id = "qa-disabled-member"
        [[profile.check]]
        id = "forbidden-bypass-header"
    "#;
    let profile = hexe_core::scanner::Profile::load(
        toml.as_bytes(),
        &hexe_core::scanner::NoCheckSource,
        &hexe_core::scanner::NoFileResolver,
    )
    .expect("profile loads");
    let ids: Vec<&str> = profile
        .selected_checks(&reg)
        .iter()
        .map(|c| c.id())
        .collect();
    assert_eq!(
        ids,
        ["forbidden-bypass-header"],
        "unexpected issue: a profile selects disabled `qa-disabled-member`"
    );
}

/// SC5: the two checks that waited for SC5 are loaded, enabled and offered
/// at their points (no `disabled = true` left in the built-ins).
#[test]
fn sc5_reenabled_checks_are_enabled() {
    let reg = hexe_core::scanner::CheckRegistry::builtin().unwrap();
    for id in SC5_REENABLED {
        let c = reg
            .get(id)
            .unwrap_or_else(|| panic!("unknown check `{id}`"));
        assert!(
            !c.is_disabled(),
            "no issue: `{id}` is still disabled (waits for SC5)"
        );
    }
}
