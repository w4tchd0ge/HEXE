//! SR2 safe host/URL surface checks (roadmap §5 M2, G3): TP, safe twin, FP
//! traps and FN variants per check, plus the four roadmap cases — matched,
//! not matched, inconclusive and the budget cap (a patched `max_requests`
//! that leaves payloads unsent ends inconclusive, never "clean"; the stated
//! budget is a standing bar on every run). The traps are the false
//! positives a URL probe meets on real hosts: a catch-all that answers every
//! name 200 with the home page, one that echoes the path into a 200 "no such
//! page", a redirect to a login page, a router that ignores an unknown
//! suffix, an HTML page that quotes the marker text, random 500s. Apps are
//! deterministic toys keyed on the request path; nothing leaves loopback.

use std::sync::Arc;

use hexe_core::findings::Severity;

use crate::apps::random_500;
use crate::fixture::{
    app, get, grade, post_form, AppFactory, Band, Case, Evidence, Expect, Fixture,
};
use crate::req::Req;
use crate::server::Reply;

/// The SR2 checks (roadmap §3 WSTG-CONF order).
pub const SR2_CHECKS: &[&str] = &[
    "backup-file-probe",
    "vcs-metadata-exposed",
    "crossdomain-policy-probe",
    "http-methods-probe",
];

/// The safe profile SR2 adds (roadmap §5 M2).
pub const SURFACE_PROFILE: &str = "surface";

const BFP: &str = "backup-file-probe";
const VCS: &str = "vcs-metadata-exposed";
const CDP: &str = "crossdomain-policy-probe";
const HMP: &str = "http-methods-probe";

/// Every SR2 fixture.
pub fn all() -> Vec<Fixture> {
    let mut v = Vec::new();
    v.extend(backup_file_probe());
    v.extend(vcs_metadata_exposed());
    v.extend(crossdomain_policy_probe());
    v.extend(http_methods_probe());
    v
}

// --- shared pages ------------------------------------------------------------

/// The page the scanned row asked for.
pub const HOME: &str = "<html><head><title>Shop</title></head><body><h1>Welcome to the shop</h1>\
     <p>Fresh offers every day.</p><ul><li>Kettle</li><li>Teapot</li><li>Mugs</li></ul></body></html>";
/// A plain 404 page.
pub const NOT_FOUND: &str =
    "<html><head><title>404 Not Found</title></head><body><h1>Not Found</h1></body></html>";
/// The login page a redirect lands on.
const LOGIN_PAGE: &str =
    "<html><head><title>Sign in</title></head><body><form><input name=user></form></body></html>";
/// A backup copy of the page's server-side source.
const PHP_SOURCE: &str =
    "<?php\n// shop front page\n$db = new PDO($dsn, 'shop', 'hexe-not-a-real-secret');\n\
     $rows = $db->query('SELECT name FROM items');\nforeach ($rows as $r) { echo $r['name']; }\n";

/// Not found for everything but `routes`, which answer `(path, body)` 200.
fn site(routes: &[(&'static str, &'static str)]) -> AppFactory {
    let routes = routes.to_vec();
    app(move |req, _ctx| route(req, &routes).unwrap_or_else(|| Reply::new(404, NOT_FOUND)))
}

/// The reply for `req.path` among `routes`.
fn route(req: &Req, routes: &[(&str, &str)]) -> Option<Reply> {
    routes
        .iter()
        .find(|(p, _)| *p == req.path)
        .map(|(_, body)| Reply::ok(*body))
}

/// `routes`, and every other name answered by `other` (the catch-all traps).
fn catch_all(
    routes: &[(&'static str, &'static str)],
    other: impl Fn(&Req) -> Reply + Send + Sync + 'static,
) -> AppFactory {
    let routes = routes.to_vec();
    let other = Arc::new(other);
    app(move |req, _ctx| route(req, &routes).unwrap_or_else(|| other(req)))
}

/// A 200 "no such page" that echoes the path (a soft 404).
fn echo_404(req: &Req) -> Reply {
    Reply::ok(format!(
        "<html><head><title>Shop</title></head><body><p>Sorry, we have no page at {}.</p>\
         <p>Try the search box.</p></body></html>",
        req.path
    ))
}

/// The client's body cap in the truncation fixtures.
const TRUNC_CAP: usize = 4096;

/// A 200 whose body streams far past [`TRUNC_CAP`] (the client cuts it).
fn huge() -> Reply {
    let mut r = Reply::ok("");
    r.body = crate::server::Body::Huge(256 * 1024);
    r
}

/// `routes`, `cut` answered with a body the client cuts, 404 otherwise.
fn truncated_at(routes: &[(&'static str, &'static str)], cut: &'static str) -> AppFactory {
    let routes = routes.to_vec();
    app(move |req, _ctx| {
        if req.path == cut {
            return huge();
        }
        route(req, &routes).unwrap_or_else(|| Reply::new(404, NOT_FOUND))
    })
}

/// `routes`, and a fresh dynamic page (tokens, timestamps, varying length)
/// for every other name.
fn dynamic_catch_all(routes: &[(&'static str, &'static str)]) -> AppFactory {
    let routes = routes.to_vec();
    app(move |req, ctx| {
        route(req, &routes)
            .unwrap_or_else(|| Reply::ok(crate::apps::dynamic_page(ctx, "<p>Shop</p>")))
    })
}

/// A redirect to the login page.
fn to_login(_req: &Req) -> Reply {
    Reply::new(302, "").header("Location", "/login")
}

// --- backup-file-probe -------------------------------------------------------------

const PAGE: &str = "/app/index.php";

/// The `backup-file-probe` fixtures.
pub fn backup_file_probe() -> Vec<Fixture> {
    let req = get(PAGE, &[]);
    let f = |slug, case, expect, app| {
        Fixture::new(BFP, slug, case, expect, req.clone(), "@path.suffix", app)
    };
    vec![
        f(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Certain))),
            site(&[(PAGE, HOME), ("/app/index.php.bak", PHP_SOURCE)]),
        )
        .evidence(Evidence::Span("hexe-not-a-real-secret")),
        f(
            "twin",
            Case::Twin,
            Expect::NotMatched,
            site(&[(PAGE, HOME)]),
        ),
        // Every unknown name answers 200 with the home page (an SPA fallback).
        f(
            "trap_catch_all_home",
            Case::Trap("catch-all-200"),
            Expect::NotMatched,
            catch_all(&[(PAGE, HOME)], |_| Reply::ok(HOME)),
        ),
        // A 200 soft 404 that echoes the path.
        f(
            "trap_soft_404_echo",
            Case::Trap("soft-404"),
            Expect::NotMatched,
            catch_all(&[(PAGE, HOME)], echo_404),
        ),
        f(
            "trap_redirect_login",
            Case::Trap("redirect-to-login"),
            Expect::NotMatched,
            catch_all(&[(PAGE, HOME), ("/login", LOGIN_PAGE)], to_login),
        ),
        // Every unknown name gets a fresh dynamic page (tokens, timestamps).
        f(
            "trap_catch_all_dynamic",
            Case::Trap("dynamic"),
            Expect::NotMatched,
            dynamic_catch_all(&[(PAGE, HOME)]),
        ),
        // The router drops an unknown suffix and serves the page itself.
        f(
            "trap_suffix_ignored",
            Case::Trap("suffix-ignored"),
            Expect::NotMatched,
            app(|req, _ctx| {
                if req.path.starts_with(PAGE) {
                    Reply::ok(HOME)
                } else {
                    Reply::new(404, NOT_FOUND)
                }
            }),
        ),
        // A 200 error page whose title says so (and differs per name).
        f(
            "trap_titled_error_page",
            Case::Trap("soft-404-title"),
            Expect::NotMatched,
            catch_all(&[(PAGE, HOME)], |req| {
                Reply::ok(format!(
                    "<html><head><title>Error: page not found</title></head><body>{}{}</body></html>",
                    req.path,
                    "x".repeat(req.path.len() * 7 % 90)
                ))
            }),
        ),
        f(
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            random_500(site(&[(PAGE, HOME)])),
        ),
        // An editor's `~` copy, a static text file (no source marker).
        f(
            "var_tilde",
            Case::Variant("tilde"),
            Expect::Fire(Some(grade(Severity::Medium, Band::Firm))),
            site(&[
                (PAGE, HOME),
                (
                    "/app/index.php~",
                    "shop front page, draft 3\nitems: kettle, teapot, mugs\n",
                ),
            ]),
        ),
        // A wildcard host is judged, not given up on: the copy stands out
        // from the home page every random name gets.
        f(
            "var_wildcard_host",
            Case::Variant("wildcard-host"),
            Expect::Fire(None),
            catch_all(&[(PAGE, HOME), ("/app/index.php.bak", PHP_SOURCE)], |_| {
                Reply::ok(HOME)
            }),
        ),
        // A path that names no file: nothing to derive a backup name from.
        Fixture::new(
            BFP,
            "na_no_extension",
            Case::Twin,
            Expect::NotApplicable,
            get("/app/dashboard", &[]),
            "@path.suffix",
            site(&[("/app/dashboard", HOME), ("/app/dashboard.bak", PHP_SOURCE)]),
        ),
        // A POST row is never re-sent: the check probes with GET rows only.
        Fixture::new(
            BFP,
            "na_post_row",
            Case::Twin,
            Expect::NotApplicable,
            post_form(PAGE, "q=1", &[]),
            "@path.suffix",
            site(&[(PAGE, HOME), ("/app/index.php.bak", PHP_SOURCE)]),
        ),
        // The baseline is not a page (a 404 row): nothing to back up.
        f(
            "na_missing_page",
            Case::Twin,
            Expect::NotApplicable,
            site(&[("/app/index.php.bak", PHP_SOURCE)]),
        ),
        // Budget cap: room for the baseline, the five controls and one payload.
        f(
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            site(&[(PAGE, HOME)]),
        )
        .patch("max_requests = 11", "max_requests = 7"),
    ]
}

// --- vcs-metadata-exposed --------------------------------------------------------------

const GIT_HEAD: &str = "ref: refs/heads/main\n";
const GIT_CONFIG: &str =
    "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = false\n";
const HG_REQUIRES: &str = "dotencode\nfncache\ngeneraldelta\nrevlogv1\nsparserevlog\nstore\n";

/// The `vcs-metadata-exposed` fixtures.
pub fn vcs_metadata_exposed() -> Vec<Fixture> {
    let req = get("/shop/items?page=2", &[]);
    let f = |slug, case, expect, app| {
        Fixture::new(VCS, slug, case, expect, req.clone(), "@path.full", app)
    };
    let home = ("/shop/items", HOME);
    vec![
        f(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Medium, Band::Certain))),
            site(&[home, ("/.git/HEAD", GIT_HEAD), ("/.git/config", GIT_CONFIG)]),
        )
        .evidence(Evidence::Span("refs/heads/main")),
        f("twin", Case::Twin, Expect::NotMatched, site(&[home])),
        f(
            "trap_catch_all_home",
            Case::Trap("catch-all-200"),
            Expect::NotMatched,
            catch_all(&[home], |_| Reply::ok(HOME)),
        ),
        f(
            "trap_soft_404_echo",
            Case::Trap("soft-404"),
            Expect::NotMatched,
            catch_all(&[home], echo_404),
        ),
        f(
            "trap_redirect_login",
            Case::Trap("redirect-to-login"),
            Expect::NotMatched,
            catch_all(&[home, ("/login", LOGIN_PAGE)], to_login),
        ),
        f(
            "trap_catch_all_dynamic",
            Case::Trap("dynamic"),
            Expect::NotMatched,
            dynamic_catch_all(&[home]),
        ),
        // A help page served for every name that quotes the marker text.
        f(
            "trap_quoted_marker",
            Case::Trap("quoted-marker"),
            Expect::NotMatched,
            catch_all(&[home], |_| {
                Reply::ok(
                    "<html><body><h2>Deploying</h2><p>Your <code>.git/HEAD</code> reads \
                     <code>ref: refs/heads/main</code> after a fresh clone; <code>[core]</code> \
                     holds repositoryformatversion = 0.</p></body></html>",
                )
            }),
        ),
        // The metadata directory exists but is denied.
        f(
            "trap_denied_dir",
            Case::Trap("forbidden"),
            Expect::NotMatched,
            app(move |req, _ctx| {
                if req.path.starts_with("/.git/") || req.path.starts_with("/.hg/") {
                    Reply::new(403, "<html><body><h1>Forbidden</h1></body></html>")
                } else if req.path == home.0 {
                    Reply::ok(HOME)
                } else {
                    Reply::new(404, NOT_FOUND)
                }
            }),
        ),
        // A host that serves the HEAD-shaped text for every name.
        f(
            "trap_marker_everywhere",
            Case::Trap("catch-all-marker"),
            Expect::NotMatched,
            catch_all(&[home], |_| Reply::ok(GIT_HEAD)),
        ),
        f(
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            random_500(site(&[home])),
        ),
        f(
            "var_detached_head",
            Case::Variant("detached-head"),
            Expect::Fire(None),
            site(&[
                home,
                ("/.git/HEAD", "4b825dc642cb6eb9a060e54bf8d69288fbee4904\n"),
            ]),
        ),
        f(
            "var_config_only",
            Case::Variant("config-only"),
            Expect::Fire(None),
            site(&[home, ("/.git/config", GIT_CONFIG)]),
        ),
        f(
            "var_hg",
            Case::Variant("hg"),
            Expect::Fire(None),
            site(&[home, ("/.hg/requires", HG_REQUIRES)]),
        ),
        f(
            "var_wildcard_host",
            Case::Variant("wildcard-host"),
            Expect::Fire(None),
            catch_all(&[home, ("/.git/HEAD", GIT_HEAD)], |_| Reply::ok(HOME)),
        ),
        Fixture::new(
            VCS,
            "na_post_row",
            Case::Twin,
            Expect::NotApplicable,
            post_form("/shop/items", "q=1", &[]),
            "@path.full",
            site(&[home, ("/.git/HEAD", GIT_HEAD)]),
        ),
        // A response cut at the client's size limit is not judged.
        f(
            "inconclusive_truncated",
            Case::Twin,
            Expect::InconclusiveBecause("size limit"),
            truncated_at(&[home], "/.git/HEAD"),
        )
        .client_cap(TRUNC_CAP),
        f(
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            site(&[home]),
        )
        .patch("max_requests = 7", "max_requests = 4"),
    ]
}

// --- crossdomain-policy-probe --------------------------------------------------------

const POLICY_WILDCARD: &str = "<?xml version=\"1.0\"?>\n<cross-domain-policy>\n  \
     <site-control permitted-cross-domain-policies=\"all\"/>\n  \
     <allow-access-from domain=\"*\" secure=\"false\"/>\n</cross-domain-policy>\n";
const POLICY_NAMED: &str = "<?xml version=\"1.0\"?>\n<cross-domain-policy>\n  \
     <allow-access-from domain=\"media.shop.test\"/>\n</cross-domain-policy>\n";
const CLIENT_POLICY_WILDCARD: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<access-policy>\
     <cross-domain-access><policy><allow-from http-request-headers=\"*\"><domain uri=\"*\"/>\
     </allow-from><grant-to><resource path=\"/\" include-subpaths=\"true\"/></grant-to></policy>\
     </cross-domain-access></access-policy>\n";

/// The `crossdomain-policy-probe` fixtures.
pub fn crossdomain_policy_probe() -> Vec<Fixture> {
    let req = get("/shop/items", &[]);
    let f = |slug, case, expect, app| {
        Fixture::new(CDP, slug, case, expect, req.clone(), "@path.full", app)
    };
    let home = ("/shop/items", HOME);
    vec![
        f(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Low, Band::Certain))),
            site(&[home, ("/crossdomain.xml", POLICY_WILDCARD)]),
        )
        .evidence(Evidence::Span("domain=\"*\"")),
        // A policy that names one trusted domain.
        f(
            "twin",
            Case::Twin,
            Expect::NotMatched,
            site(&[home, ("/crossdomain.xml", POLICY_NAMED)]),
        ),
        f(
            "twin_no_policy",
            Case::Twin,
            Expect::NotMatched,
            site(&[home]),
        ),
        f(
            "trap_catch_all_home",
            Case::Trap("catch-all-200"),
            Expect::NotMatched,
            catch_all(&[home], |_| Reply::ok(HOME)),
        ),
        f(
            "trap_redirect_login",
            Case::Trap("redirect-to-login"),
            Expect::NotMatched,
            catch_all(&[home, ("/login", LOGIN_PAGE)], to_login),
        ),
        // A documentation page that shows a wildcard policy as text.
        f(
            "trap_quoted_policy",
            Case::Trap("quoted-marker"),
            Expect::NotMatched,
            catch_all(&[home], |_| {
                Reply::ok(
                    "<html><body><p>Never ship this:</p><pre>&lt;cross-domain-policy&gt;\
                     &lt;allow-access-from domain=\"*\"/&gt;&lt;/cross-domain-policy&gt;</pre></body></html>",
                )
            }),
        ),
        f(
            "var_client_access_policy",
            Case::Variant("client-access-policy"),
            Expect::Fire(None),
            site(&[home, ("/clientaccesspolicy.xml", CLIENT_POLICY_WILDCARD)]),
        ),
        Fixture::new(
            CDP,
            "na_post_row",
            Case::Twin,
            Expect::NotApplicable,
            post_form("/shop/items", "q=1", &[]),
            "@path.full",
            site(&[home, ("/crossdomain.xml", POLICY_WILDCARD)]),
        ),
        f(
            "inconclusive_truncated",
            Case::Twin,
            Expect::InconclusiveBecause("size limit"),
            truncated_at(&[home], "/crossdomain.xml"),
        )
        .client_cap(TRUNC_CAP),
        // Budget cap: one of the two policy files fits.
        f(
            "budget_cut",
            Case::Twin,
            Expect::InconclusiveBecause("budget exhausted"),
            site(&[home]),
        )
        .patch("max_requests = 2", "max_requests = 1"),
    ]
}

// --- http-methods-probe --------------------------------------------------------------

const STATIC_PAGE: &str = "/static/about.html";

/// The page at `STATIC_PAGE`, and `OPTIONS` answered `status` with `allow`
/// (none when empty) and `extra` headers.
fn methods_app(
    status: u16,
    allow: &'static str,
    extra: &'static [(&'static str, &'static str)],
) -> AppFactory {
    app(move |req, _ctx| {
        if req.method == "OPTIONS" {
            let mut r = Reply::new(status, "");
            if !allow.is_empty() {
                r = r.header("Allow", allow);
            }
            for (n, v) in extra {
                r = r.header(n, *v);
            }
            return r;
        }
        if req.method != "GET" && req.method != "HEAD" {
            return Reply::new(405, "").header("Allow", "GET, HEAD, OPTIONS");
        }
        if req.path == STATIC_PAGE || req.path.starts_with("/api/") {
            Reply::ok(HOME)
        } else {
            Reply::new(404, NOT_FOUND)
        }
    })
}

/// The `http-methods-probe` fixtures.
pub fn http_methods_probe() -> Vec<Fixture> {
    let req = get(STATIC_PAGE, &[]);
    let f = |slug, case, expect, app| {
        Fixture::new(HMP, slug, case, expect, req.clone(), "@method", app)
    };
    vec![
        f(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Low, Band::Tentative))),
            methods_app(200, "GET, HEAD, OPTIONS, PUT, DELETE", &[]),
        )
        .evidence(Evidence::Span("PUT, DELETE")),
        f(
            "twin",
            Case::Twin,
            Expect::NotMatched,
            methods_app(200, "GET, HEAD, OPTIONS", &[]),
        ),
        f(
            "var_trace",
            Case::Variant("trace"),
            Expect::Fire(None),
            methods_app(204, "GET, HEAD, TRACE", &[]),
        ),
        f(
            "var_webdav",
            Case::Variant("webdav"),
            Expect::Fire(None),
            methods_app(
                200,
                "OPTIONS, GET, HEAD, PROPFIND, MKCOL",
                &[("DAV", "1,2")],
            ),
        ),
        // A refusal that lists methods is no advertisement of the resource.
        f(
            "trap_405_lists_methods",
            Case::Trap("405-lists-methods"),
            Expect::NotMatched,
            methods_app(405, "GET, HEAD, PUT", &[]),
        ),
        // CORS method lists are not the resource's `Allow`.
        f(
            "trap_cors_methods",
            Case::Trap("cors-methods"),
            Expect::NotMatched,
            methods_app(
                204,
                "GET, HEAD, OPTIONS",
                &[("Access-Control-Allow-Methods", "GET, PUT, DELETE")],
            ),
        ),
        f(
            "trap_redirect_login",
            Case::Trap("redirect-to-login"),
            Expect::NotMatched,
            app(|req, _ctx| {
                if req.method == "OPTIONS" {
                    Reply::new(302, "")
                        .header("Location", "/login")
                        .header("Allow", "GET, PUT")
                } else {
                    Reply::ok(HOME)
                }
            }),
        ),
        // A word in the body is not a header.
        f(
            "trap_body_mentions",
            Case::Trap("body-mentions"),
            Expect::NotMatched,
            app(|_req, _ctx| Reply::ok("<p>Allow: PUT, DELETE are disabled here.</p>")),
        ),
        // An API route is expected to take write methods.
        Fixture::new(
            HMP,
            "na_api_route",
            Case::Twin,
            Expect::NotApplicable,
            get("/api/v1/items", &[]),
            "@method",
            methods_app(200, "GET, PUT, DELETE", &[]),
        ),
        Fixture::new(
            HMP,
            "na_post_row",
            Case::Twin,
            Expect::NotApplicable,
            post_form(STATIC_PAGE, "q=1", &[]),
            "@method",
            methods_app(200, "GET, PUT, DELETE", &[]),
        ),
        f(
            "inconclusive_truncated",
            Case::Twin,
            Expect::InconclusiveBecause("size limit"),
            app(|req, _ctx| {
                if req.method == "OPTIONS" {
                    huge().header("Allow", "GET, PUT")
                } else {
                    Reply::ok(HOME)
                }
            }),
        )
        .client_cap(TRUNC_CAP),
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
}

check_mod!(backup_file_probe_tests, "backup-file-probe";
    tp, twin, trap_catch_all_home, trap_soft_404_echo, trap_redirect_login, trap_catch_all_dynamic,
    trap_suffix_ignored,
    trap_titled_error_page, trap_random_500, var_tilde, var_wildcard_host, na_no_extension, na_post_row,
    na_missing_page, budget_cut);
check_mod!(vcs_metadata_exposed_tests, "vcs-metadata-exposed";
    tp, twin, trap_catch_all_home, trap_soft_404_echo, trap_redirect_login, trap_catch_all_dynamic,
    trap_quoted_marker,
    trap_denied_dir, trap_marker_everywhere, trap_random_500, var_detached_head, var_config_only,
    var_hg, var_wildcard_host, na_post_row, inconclusive_truncated, budget_cut);
check_mod!(crossdomain_policy_probe_tests, "crossdomain-policy-probe";
    tp, twin, twin_no_policy, trap_catch_all_home, trap_redirect_login, trap_quoted_policy,
    var_client_access_policy, na_post_row, inconclusive_truncated, budget_cut);
check_mod!(http_methods_probe_tests, "http-methods-probe";
    tp, twin, var_trace, var_webdav, trap_405_lists_methods, trap_cors_methods,
    trap_redirect_login, trap_body_mentions, na_api_route, na_post_row, inconclusive_truncated);

/// "Safe" (the brief): every request an SR2 check sends is `GET`, `HEAD` or
/// `OPTIONS`, with no body, whatever the fixture; and each is offered as
/// an active (never intrusive) check.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sr2_checks_send_only_safe_methods() {
    use std::sync::Mutex;
    let reg = hexe_core::scanner::CheckRegistry::builtin().unwrap();
    for check in SR2_CHECKS {
        let c = reg
            .get(check)
            .unwrap_or_else(|| panic!("unknown check `{check}`"));
        assert_eq!(
            c.class(),
            hexe_core::scanner::ScanClass::Active,
            "{check}: class"
        );
        let f = crate::assert::fixture(check, "tp");
        let seen: Arc<Mutex<Vec<(String, usize)>>> = Arc::default();
        let log = seen.clone();
        let inner = (f.app)();
        let spy: crate::server::App = Arc::new(move |req, ctx| {
            log.lock()
                .unwrap()
                .push((req.method.clone(), req.body.len()));
            inner(req, ctx)
        });
        let run = crate::assert::run_or_panic(
            &f,
            crate::fixture::RunOpts {
                app: Some(spy),
                ..crate::fixture::RunOpts::default()
            },
        )
        .await;
        let _ = crate::assert::report_of(&f, &run);
        let seen = seen.lock().unwrap();
        assert!(!seen.is_empty(), "{check}: nothing was sent");
        for (method, body) in seen.iter() {
            assert!(
                matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS"),
                "{check}: unsafe method {method}"
            );
            assert_eq!(*body, 0, "{check}: a probe carried a body");
        }
    }
}

/// G3: the `surface` profile started on one point of a GET row runs every
/// member at a point it takes (the path suffix, the whole path, the
/// method), reports each, and the members that have something to find fire.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn surface_profile_runs_each_member_at_its_own_point() {
    use hexe_core::scanner::{load_builtin_profiles, offered_builtin_profiles, CheckRegistry};
    let profiles = load_builtin_profiles().unwrap();
    let surface = profiles
        .iter()
        .find(|p| p.id() == SURFACE_PROFILE)
        .unwrap_or_else(|| panic!("no `{SURFACE_PROFILE}` profile"));
    assert!(
        offered_builtin_profiles(false)
            .unwrap()
            .iter()
            .any(|p| p.id() == SURFACE_PROFILE),
        "the surface profile is safe: offered without an Oracle or intrusive checks"
    );
    let mut registry = CheckRegistry::builtin().unwrap();
    surface.register_into(&mut registry);
    let ids: Vec<&str> = surface
        .selected_checks(&registry)
        .iter()
        .map(|c| c.id())
        .collect();
    assert_eq!(ids, SR2_CHECKS, "surface members");

    // One app with something for every member, scanned from a query value.
    let shop: AppFactory = app(|req, _ctx| {
        if req.method == "OPTIONS" {
            return Reply::new(200, "").header("Allow", "GET, HEAD, OPTIONS, PUT");
        }
        match req.path.as_str() {
            "/app/index.php" => Reply::ok(HOME),
            "/app/index.php.bak" => Reply::ok(PHP_SOURCE),
            "/.git/HEAD" => Reply::ok(GIT_HEAD),
            "/crossdomain.xml" => Reply::ok(POLICY_WILDCARD),
            _ => Reply::new(404, NOT_FOUND),
        }
    });
    let f = Fixture::new(
        BFP,
        "surface-profile",
        Case::Tp,
        Expect::Fire(None),
        get("/app/index.php?lang=en", &[]),
        "lang",
        shop,
    );
    let outcomes = run_profile(&f, surface, &registry).await;
    let verdicts: Vec<(String, String)> = outcomes
        .iter()
        .map(|(id, v)| (id.clone(), crate::assert::describe(v)))
        .collect();
    assert_eq!(outcomes.len(), SR2_CHECKS.len(), "{verdicts:?}");
    for (id, v) in &outcomes {
        assert!(v.matched(), "{id}: {}", crate::assert::describe(v));
    }
}

/// Runs `profile` from fixture `f`'s point against its app, through a
/// scope-attached runner on the in-scope listener (as `fixture::run` does
/// for one check); each member's id and verdict.
async fn run_profile(
    f: &Fixture,
    profile: &hexe_core::scanner::Profile,
    registry: &hexe_core::scanner::CheckRegistry,
) -> Vec<(String, hexe_core::scanner::Verdict)> {
    use hexe_core::http::HttpMessage;
    use hexe_core::net::{Client, ClientConfig, Scheme, Target};
    use hexe_core::scanner::{InsertionTarget, ScanRunner};
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};
    use hexe_core::send::SendEngine;
    use tokio_util::sync::CancellationToken;

    let msg = HttpMessage::request(f.request.clone().into_bytes());
    let point = crate::fixture::find_point(&msg, f.point).expect("the fixture's point");
    let server = crate::server::Server::start((f.app)(), crate::server::Ctx::new(&f.id, 1.0))
        .await
        .expect("bind");
    let scope = SharedScope::new(
        Scope::new().include(
            ScopeRule::host("127.0.0.1")
                .and_then(|r| r.with_ports(&server.in_addr.port().to_string()))
                .expect("scope"),
        ),
    );
    let runner = ScanRunner::new(SendEngine::new(
        Client::new(ClientConfig::default()).expect("client"),
    ))
    .with_scope(scope);
    let addr = server.in_addr;
    let target = InsertionTarget::at_point(
        Target::new(Scheme::Http, addr.ip().to_string(), addr.port()),
        msg,
        point,
    );
    let outcomes = profile
        .run(
            &runner,
            &target,
            registry,
            "gt-surface",
            &CancellationToken::new(),
        )
        .await;
    assert_eq!(
        server.out_count(),
        0,
        "scope: the out-of-scope listener was contacted"
    );
    outcomes
        .into_iter()
        .map(|o| {
            let v = match o.result {
                Ok(r) => r.verdict,
                Err(e) => panic!("{}: run error {e}", o.check_id),
            };
            (o.check_id, v)
        })
        .collect()
}

/// `dedup = "host"`: the metadata directory found from two different rows
/// of one host is one book entry with two occurrences, not two issues.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vcs_issue_is_one_per_host_whichever_row_found_it() {
    use hexe_core::scanner::{IssueBook, HOST_PATH};
    let f = crate::assert::fixture(VCS, "tp");
    let check = crate::fixture::load_check(VCS, &[]).unwrap();
    let mut book = IssueBook::new();
    let first = crate::assert::run_or_panic(&f, crate::fixture::RunOpts::default()).await;
    book.record_report(&check, &first.target, crate::assert::report_of(&f, &first));
    let other = crate::assert::run_or_panic(
        &f,
        crate::fixture::RunOpts {
            request: Some(get("/account/orders/17", &["Cookie: s=1"])),
            ..crate::fixture::RunOpts::default()
        },
    )
    .await;
    let same_server = hexe_core::scanner::InsertionTarget {
        target: first.target.target.clone(),
        ..other.target.clone()
    };
    book.record_report(&check, &same_server, crate::assert::report_of(&f, &other));
    assert_eq!(book.len(), 1, "dedup: {} entries for one host", book.len());
    let e = &book.entries()[0];
    assert_eq!(e.occurrences, 2, "dedup: occurrences");
    assert_eq!(e.key.path_template, HOST_PATH, "dedup: a host-level key");
}
