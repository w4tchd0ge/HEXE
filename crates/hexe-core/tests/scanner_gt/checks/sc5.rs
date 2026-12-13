//! SC5 checks (plan §7 "SC5": variables, steps, pairs): TP, safe twin, FP
//! traps and FN variants per check, the standard T5/T6/T9 cases, the
//! `time-delay` delay-scaling upgrade (E9), and the SC5 acceptance extras
//! (evidence, buster safety, load-time refusal, refused-without-params,
//! classes, budgets, the demo shop IDOR).
//!
//! Apps are deterministic toys that react to what the request carries, so
//! they work with whatever benign `hexe…` marker the check ships. Three
//! conventions the built-in checks must follow (benign markers only, never a
//! working attack string):
//! - `boolean-differential`'s built-in pair: the shape expected to behave
//!   like the original carries [`BOOL_TRUE`], the diverging one [`BOOL_FALSE`].
//! - `time-delay` scaling: a shape asks for `k` times the delay with
//!   `hexeTIMING_DELAY_x<k>` (or by repeating the marker `k` times); the
//!   shipped single marker means `k = 1`.
//! - `stored-reflection` / `persistent-mass-assignment` read a second URL
//!   from the scan-time parameter [`READ_URL`] (`{{params.read_url}}`).
//!
//! Nothing leaves loopback.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use hexe_core::findings::Severity;

use crate::apps::{dynamic_page, random_500, BLOCKED};
use crate::fixture::{
    app, get, grade, post_form, post_json, AppFactory, Band, Case, Evidence, Expect, Fixture, Grade,
};
use crate::req::{Req, Src};
use crate::server::{App, Ctx, Reply};

/// The SC5 checks (plan §7 order; the `time-delay` upgrade is extra
/// fixtures on the SC1 check, see [`time_delay_scaling`]).
pub const SC5_CHECKS: &[&str] = &[
    "object-reference-neighbour",
    "stored-reflection",
    "cache-poisoning-confirm",
    "persistent-mass-assignment",
    "normalisation-collision",
    "boolean-differential",
];

/// The SC5 checks that change server state (plan §7, §11 Q4): intrusive.
pub const SC5_INTRUSIVE: &[&str] = &[
    "stored-reflection",
    "cache-poisoning-confirm",
    "persistent-mass-assignment",
];

/// The scan-time parameter naming the second URL a stored check reads.
pub const READ_URL: &str = "read_url";
/// The built-in `boolean-differential` true shape carries this.
pub const BOOL_TRUE: &str = "hexeTRUE";
/// The built-in `boolean-differential` false shape carries this.
pub const BOOL_FALSE: &str = "hexeFALSE";

/// Every SC5 fixture (the `time-delay` scaling fixtures included).
pub fn all() -> Vec<Fixture> {
    let mut v = Vec::new();
    v.extend(object_reference_neighbour());
    v.extend(stored_reflection());
    v.extend(cache_poisoning_confirm());
    v.extend(persistent_mass_assignment());
    v.extend(normalisation_collision());
    v.extend(boolean_differential());
    v.extend(time_delay_scaling());
    v
}

const fn verified(severity: Severity, band: Band) -> Grade {
    Grade {
        severity,
        band,
        verify: true,
    }
}

// --- object-reference-neighbour --------------------------------------------------

const ORN: &str = "object-reference-neighbour";
/// The caller's own record.
const OWN: u64 = 1001;
const USER: &str = "/api/1/users/1001";

/// A record per id (different bodies per id).
fn record(id: u64) -> String {
    format!(
        "{{\"id\":{id},\"name\":\"user-{id}\",\"email\":\"u{id}@shop.test\",\
         \"account\":\"acme-{id}\",\"since\":\"2024-0{}-1{}\"}}",
        id % 9 + 1,
        id % 7
    )
}

#[derive(Clone, Copy)]
enum Users {
    /// Any existing record to anyone (the flaw).
    Idor,
    /// Only the caller's own record; 403 for another existing id.
    OwnerOnly,
    /// Only the caller's own record; a generic "not found" 200 otherwise.
    NotFound200,
    /// The id is ignored: always the caller's record, with per-response
    /// junk (timestamp, nonce, varying padding).
    IgnoresIdDynamic,
}

/// A toy user service reading the id with `id`.
fn users(mode: Users, id: fn(&Req) -> Option<String>) -> AppFactory {
    app(move |req, ctx| {
        let json = |status: u16, body: String| Reply::new(status, body).ctype("application/json");
        let raw = id(req).unwrap_or_default();
        let parsed = raw
            .parse::<u64>()
            .ok()
            .filter(|_| raw.len() <= 12 && raw.bytes().all(|b| b.is_ascii_digit()));
        let exists = parsed.is_some_and(|n| (1000..=1010).contains(&n));
        match mode {
            Users::Idor => match parsed {
                Some(n) if exists => json(200, record(n)),
                _ => json(404, "{\"error\":\"no such user\"}".into()),
            },
            Users::OwnerOnly => match parsed {
                Some(OWN) => json(200, record(OWN)),
                Some(_) if exists => json(403, "{\"error\":\"forbidden\"}".into()),
                _ => json(404, "{\"error\":\"no such user\"}".into()),
            },
            Users::NotFound200 => match parsed {
                Some(OWN) => json(200, record(OWN)),
                _ => json(200, "{\"error\":\"not found\"}".into()),
            },
            Users::IgnoresIdDynamic => {
                let n = ctx.seq.load(std::sync::atomic::Ordering::SeqCst);
                json(
                    200,
                    format!(
                        "{{\"user\":{},\"generated\":\"2026-12-02T10:{:02}:{:02}Z\",\
                         \"nonce\":\"{}\",\"pad\":\"{}\"}}",
                        record(OWN),
                        n % 60,
                        (n * 7) % 60,
                        ctx.token(),
                        ".".repeat(8 + (n * 13) % 40)
                    ),
                )
            }
        }
    })
}

fn last_segment(req: &Req) -> Option<String> {
    req.path.rsplit('/').next().map(str::to_owned)
}

fn query_id(req: &Req) -> Option<String> {
    req.query("id")
}

fn json_id(req: &Req) -> Option<String> {
    req.json("id")
}

/// The `object-reference-neighbour` fixtures.
pub fn object_reference_neighbour() -> Vec<Fixture> {
    let path = "path[3]";
    vec![
        Fixture::new(
            ORN,
            "tp",
            Case::Tp,
            // Plan §7: medium, tentative; the verify step asks for an
            // ownership check.
            Expect::Fire(Some(verified(Severity::Medium, Band::Tentative))),
            get(USER, &[]),
            path,
            users(Users::Idor, last_segment),
        )
        .evidence(Evidence::ProbeTxn),
        Fixture::new(
            ORN,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(USER, &[]),
            path,
            users(Users::OwnerOnly, last_segment),
        ),
        Fixture::new(
            ORN,
            "trap_not_found_200",
            Case::Trap("not-found-200"),
            Expect::Quiet,
            get(USER, &[]),
            path,
            users(Users::NotFound200, last_segment),
        ),
        Fixture::new(
            ORN,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            get(USER, &[]),
            path,
            users(Users::IgnoresIdDynamic, last_segment),
        ),
        Fixture::new(
            ORN,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            get(USER, &[]),
            path,
            random_500(users(Users::OwnerOnly, last_segment)),
        ),
        // Plan §7 safety: GET only. A neighbour id is never sent with a
        // state-changing method (no probe at all, `NotApplicable`).
        Fixture::new(
            ORN,
            "trap_delete_method",
            Case::Trap("state-changing"),
            Expect::NotApplicable,
            crate::fixture::with_body("DELETE", USER, "application/json", "", &[]),
            path,
            users(Users::Idor, last_segment),
        ),
        Fixture::new(
            ORN,
            "var_query_param",
            Case::Variant("param"),
            Expect::Fire(None),
            get("/api/1/orders?id=1001", &[]),
            "id",
            users(Users::Idor, query_id),
        ),
        // Coordinator decision 2 (2026-12-07): GET/HEAD only, a POST
        // "lookup" may change state. Held back in
        // `orn_post_lookup_is_held_back` (not offered, or NotApplicable
        // with no send), so not a catalogued variant.
        Fixture::na(
            ORN,
            "var_nested_json",
            Case::Variant("nested-json"),
            "GET/HEAD only (coordinator decision 2): a POST lookup may change state; \
             held back in orn_post_lookup_is_held_back",
        ),
        // Plan §7: a UUID has no numeric neighbour.
        Fixture::new(
            ORN,
            "var_uuid",
            Case::Variant("uuid"),
            Expect::NotApplicable,
            get("/api/1/users/6f1c0c6e-2b1d-4c1e-9a65-3f4b2d1e0a77", &[]),
            path,
            users(Users::Idor, last_segment),
        ),
        Fixture::na(
            ORN,
            "var_cookie",
            Case::Variant("cookie"),
            "an object id in a cookie is a session, not a reference (cookie.* not in contexts)",
        ),
    ]
}

// --- stored-reflection ---------------------------------------------------------

const SR: &str = "stored-reflection";
const COMMENTS: &str = "/app/1/comments";

#[derive(Clone, Copy, Default)]
struct Book {
    /// New comments are stored.
    stores: bool,
    /// The POST response lists the comments (else it only thanks).
    lists_on_post: bool,
    /// The POST response echoes what was sent ("You wrote: …").
    echoes: bool,
    /// Per-response junk.
    dynamic: bool,
}

/// A toy guestbook: `POST /app/<n>/comments` (form `text` or JSON `text`),
/// `GET /app/<n>/wall` lists the comments.
fn guestbook(b: Book) -> AppFactory {
    Arc::new(move || {
        let stored: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(vec![
            "Great shop!".into(),
            "Fast delivery.".into(),
        ]));
        let a: App = Arc::new(move |req: &Req, ctx: &Ctx| {
            let listing = || {
                let items: String = stored
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|c| format!("<li>{c}</li>"))
                    .collect();
                format!("<ul class=\"comments\">{items}</ul>")
            };
            let page = |inner: String| {
                if b.dynamic {
                    Reply::ok(dynamic_page(ctx, &inner))
                } else {
                    Reply::ok(format!("<html><body>{inner}</body></html>"))
                }
            };
            if req.method == "GET" && req.path.ends_with("/wall") {
                return page(listing());
            }
            if req.method == "POST" && req.path.ends_with("/comments") {
                let text = req.form("text").or_else(|| req.json("text"));
                let text = text.unwrap_or_default();
                if b.stores && !text.is_empty() {
                    stored.lock().unwrap().push(text.clone());
                }
                let mut inner = if b.lists_on_post {
                    listing()
                } else {
                    "<p>Thanks, your comment is awaiting review.</p>".to_owned()
                };
                if b.echoes {
                    inner.push_str(&format!("<p>You wrote: {text}</p>"));
                }
                return page(inner);
            }
            Reply::new(404, "<html><body>not found</body></html>")
        });
        a
    })
}

/// The `stored-reflection` fixtures.
pub fn stored_reflection() -> Vec<Fixture> {
    let form = || post_form(COMMENTS, "text=hello&author=ann", &[]);
    let listing = Book {
        stores: true,
        lists_on_post: true,
        ..Book::default()
    };
    vec![
        Fixture::new(
            SR,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Medium, Band::Firm))),
            form(),
            "text",
            guestbook(listing),
        )
        // The marker shows on step 2 (the original, re-sent); the issue
        // also names the planting probe (SC5 decision 1).
        .evidence(Evidence::Span("hexe")),
        Fixture::new(
            SR,
            "twin",
            Case::Twin,
            Expect::Quiet,
            form(),
            "text",
            guestbook(Book {
                lists_on_post: true,
                ..Book::default()
            }),
        ),
        // The step-1 response echoes the marker; nothing is stored.
        Fixture::new(
            SR,
            "trap_echo_step1",
            Case::Trap("echo"),
            Expect::Quiet,
            form(),
            "text",
            guestbook(Book {
                lists_on_post: true,
                echoes: true,
                ..Book::default()
            }),
        ),
        Fixture::new(
            SR,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            form(),
            "text",
            guestbook(Book {
                lists_on_post: true,
                dynamic: true,
                ..Book::default()
            }),
        ),
        // Second order: stored, shown only on another page, which the
        // user names as the `read_url` parameter.
        Fixture::new(
            SR,
            "var_second_order",
            Case::Variant("second-order"),
            Expect::Fire(None),
            form(),
            "text",
            guestbook(Book {
                stores: true,
                ..Book::default()
            }),
        )
        .param(READ_URL, "/app/1/wall"),
        Fixture::new(
            SR,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json(COMMENTS, r#"{"comment":{"meta":{"text":"hello"}}}"#, &[]),
            "text",
            guestbook(listing),
        ),
        Fixture::new(
            SR,
            "var_dynamic",
            Case::Variant("dynamic"),
            Expect::Fire(None),
            form(),
            "text",
            guestbook(Book {
                dynamic: true,
                ..listing
            }),
        ),
        Fixture::na(
            SR,
            "var_cookie",
            Case::Variant("cookie"),
            "a cookie value is not stored content (cookie.* not in contexts)",
        ),
    ]
}

// --- cache-poisoning-confirm -------------------------------------------------------

const CPC: &str = "cache-poisoning-confirm";
const HOME: &str = "/app/1/home?lang=en";

#[derive(Clone, Copy, Default)]
struct Cache {
    /// A shared cache answers repeats (else every response is fresh).
    cached: bool,
    /// The cache key includes the `X-*` request headers.
    keyed_on_headers: bool,
    /// The cache key includes the cookie, and responses say `Vary: Cookie`.
    vary_cookie: bool,
}

/// The cache, by key: what a test reads after the run.
pub type CacheStore = Arc<Mutex<HashMap<String, String>>>;

/// A toy page behind a cache. The page reflects every `X-*` request header
/// value (unkeyed input) in a `<meta>`; the cache key is method-less
/// `path?query` (plus the `X-*` values / the cookie when configured).
fn cache_app(c: Cache, store: CacheStore) -> App {
    Arc::new(move |req: &Req, _ctx: &Ctx| {
        let xs: Vec<String> = req
            .headers
            .iter()
            .filter(|(n, _)| n.len() > 2 && n[..2].eq_ignore_ascii_case("x-"))
            .map(|(_, v)| v.clone())
            .collect();
        let mut key = format!("{}?{}", req.path, req.query);
        if c.keyed_on_headers {
            key.push('|');
            key.push_str(&xs.join(","));
        }
        if c.vary_cookie {
            key.push('|');
            key.push_str(&req.header("cookie").unwrap_or_default());
        }
        let finish = |r: Reply, hit: &str| {
            let r = r
                .header("Cache-Control", "public, max-age=300")
                .header("X-Cache", hit);
            if c.vary_cookie {
                r.header("Vary", "Cookie")
            } else {
                r
            }
        };
        if c.cached {
            if let Some(body) = store.lock().unwrap().get(&key) {
                return finish(Reply::ok(body.clone()), "HIT");
            }
        }
        let metas: String = xs
            .iter()
            .map(|v| format!("<meta name=\"origin\" content=\"{v}\">"))
            .collect();
        let body = format!(
            "<html><head>{metas}</head><body><h1>Welcome</h1><p>Today's offers.</p></body></html>"
        );
        if c.cached {
            store.lock().unwrap().insert(key, body.clone());
        }
        finish(Reply::ok(body), "MISS")
    })
}

fn cache_factory(c: Cache) -> AppFactory {
    Arc::new(move || cache_app(c, CacheStore::default()))
}

/// The `cache-poisoning-confirm` fixtures.
pub fn cache_poisoning_confirm() -> Vec<Fixture> {
    let point = "@header.append";
    let shared = Cache {
        cached: true,
        ..Cache::default()
    };
    vec![
        Fixture::new(
            CPC,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Certain))),
            get(HOME, &[]),
            point,
            cache_factory(shared),
        )
        .evidence(Evidence::Span("hexe")),
        // Unkeyed input reflected, but nothing is cached.
        Fixture::new(
            CPC,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(HOME, &[]),
            point,
            cache_factory(Cache::default()),
        ),
        // A per-user cache: the poisoned entry only reaches the same
        // cookie (`Vary: Cookie`), never another user.
        Fixture::new(
            CPC,
            "trap_vary_cookie",
            Case::Trap("vary-cookie"),
            Expect::Quiet,
            get(HOME, &["Cookie: session=abc123"]),
            point,
            cache_factory(Cache {
                vary_cookie: true,
                ..shared
            }),
        ),
        // The header is part of the cache key: the original misses.
        Fixture::new(
            CPC,
            "trap_keyed_header",
            Case::Trap("keyed"),
            Expect::Quiet,
            get(HOME, &[]),
            point,
            cache_factory(Cache {
                keyed_on_headers: true,
                ..shared
            }),
        ),
        // No query at all: the buster starts one.
        Fixture::new(
            CPC,
            "var_no_query",
            Case::Variant("no-query"),
            Expect::Fire(None),
            get("/app/1/home", &[]),
            point,
            cache_factory(shared),
        ),
        Fixture::na(
            CPC,
            "var_cookie",
            Case::Variant("cookie"),
            "the marker goes in an appended header; a cookie is keyed per user",
        ),
    ]
}

// --- persistent-mass-assignment ------------------------------------------------------

const PMA: &str = "persistent-mass-assignment";
const PROFILE: &str = "/api/1/profile";

#[derive(Clone, Copy, Default)]
struct Store {
    /// Unknown members are stored (else only `name`).
    stores_unknown: bool,
    /// The write response echoes the object it received.
    echoes: bool,
    /// The object is under `user` (else the root).
    nested: bool,
}

/// A toy profile service: `POST /api/<n>/profile` writes, `GET` reads.
fn profile_app(s: Store) -> AppFactory {
    Arc::new(move || {
        let state: Arc<Mutex<serde_json::Map<String, serde_json::Value>>> =
            Arc::new(Mutex::new(serde_json::Map::from_iter([
                ("name".to_owned(), serde_json::json!("alice")),
                ("plan".to_owned(), serde_json::json!("basic")),
            ])));
        let a: App = Arc::new(move |req: &Req, _ctx: &Ctx| {
            let json = |status: u16, v: serde_json::Value| {
                Reply::new(status, v.to_string()).ctype("application/json")
            };
            if !req.path.ends_with("/profile") {
                return json(404, serde_json::json!({ "error": "not found" }));
            }
            if req.method == "GET" {
                return json(
                    200,
                    serde_json::Value::Object(state.lock().unwrap().clone()),
                );
            }
            let body: serde_json::Value =
                serde_json::from_slice(&req.body).unwrap_or(serde_json::Value::Null);
            let obj = if s.nested { &body["user"] } else { &body };
            let Some(obj) = obj.as_object() else {
                return json(400, serde_json::json!({ "error": "send a JSON object" }));
            };
            {
                let mut st = state.lock().unwrap();
                for (k, v) in obj {
                    if k == "name" || s.stores_unknown {
                        st.insert(k.clone(), v.clone());
                    }
                }
            }
            if s.echoes {
                json(
                    200,
                    serde_json::json!({ "status": "saved", "received": obj }),
                )
            } else {
                json(200, serde_json::json!({ "status": "saved" }))
            }
        });
        a
    })
}

/// The `persistent-mass-assignment` fixtures.
pub fn persistent_mass_assignment() -> Vec<Fixture> {
    let req = || post_json(PROFILE, r#"{"name":"alice"}"#, &[]);
    let root = "@body.json.append#";
    vec![
        Fixture::new(
            PMA,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            req(),
            root,
            profile_app(Store {
                stores_unknown: true,
                ..Store::default()
            }),
        )
        .param(READ_URL, PROFILE)
        .evidence(Evidence::Span("hexe")),
        Fixture::new(
            PMA,
            "twin",
            Case::Twin,
            Expect::Quiet,
            req(),
            root,
            profile_app(Store::default()),
        )
        .param(READ_URL, PROFILE),
        // The write response echoes the member; the read is clean.
        Fixture::new(
            PMA,
            "trap_echo_only",
            Case::Trap("echo"),
            Expect::Quiet,
            req(),
            root,
            profile_app(Store {
                echoes: true,
                ..Store::default()
            }),
        )
        .param(READ_URL, PROFILE),
        Fixture::new(
            PMA,
            "var_nested",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json(PROFILE, r#"{"user":{"name":"alice"}}"#, &[]),
            "@body.json.append#user",
            profile_app(Store {
                stores_unknown: true,
                nested: true,
                ..Store::default()
            }),
        )
        .param(READ_URL, PROFILE),
        Fixture::na(
            PMA,
            "var_cookie",
            Case::Variant("cookie"),
            "appends an object member; a cookie has none",
        ),
    ]
}

// --- normalisation-collision ---------------------------------------------------------

const NC: &str = "normalisation-collision";
const LOGIN: &str = "/app/1/login";

#[derive(Clone, Copy)]
enum Fold {
    /// Only the exact spelling is the account.
    Exact,
    /// ASCII case is folded (the flaw: `ADMIN` is `Admin`).
    Case,
    /// Surrounding whitespace is trimmed.
    Trim,
    /// Fullwidth forms fold to ASCII (the NFKC subset these fixtures use).
    Fullwidth,
    /// The name is never read: the same page for any value.
    Ignore,
}

/// Folds fullwidth ASCII (U+FF01..U+FF5E) to ASCII.
fn fold_fullwidth(s: &str) -> String {
    s.chars()
        .map(|c| match c as u32 {
            0xFF01..=0xFF5E => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// A toy login reading the name from `src`; `canon` is the account name.
fn nc_login(fold: Fold, src: Src, canon: &'static str, dynamic: bool) -> AppFactory {
    app(move |req, ctx| {
        let v = src.get(req).unwrap_or_default();
        let known = match fold {
            Fold::Exact => v == canon,
            Fold::Case => v.eq_ignore_ascii_case(canon),
            Fold::Trim => v.trim() == canon,
            Fold::Fullwidth => fold_fullwidth(&v) == canon,
            Fold::Ignore => true,
        };
        let inner = if matches!(fold, Fold::Ignore) {
            "<p>Sign-in failed.</p>".to_owned()
        } else if known {
            format!("<p>Welcome back, {canon}.</p><p>The password is wrong.</p>")
        } else {
            "<p>No account matches that name.</p><p>Create one?</p>".to_owned()
        };
        if dynamic {
            Reply::ok(dynamic_page(ctx, &inner))
        } else {
            Reply::ok(format!("<html><body>{inner}</body></html>"))
        }
    })
}

/// The `normalisation-collision` fixtures.
pub fn normalisation_collision() -> Vec<Fixture> {
    let form = || post_form(LOGIN, "username=Admin&password=hunter2x", &[]);
    let user = || Src::Form("username");
    vec![
        Fixture::new(
            NC,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Low, Band::Tentative))),
            form(),
            "username",
            nc_login(Fold::Case, user(), "Admin", false),
        )
        .evidence(Evidence::ProbeTxn),
        Fixture::new(
            NC,
            "twin",
            Case::Twin,
            Expect::Quiet,
            form(),
            "username",
            nc_login(Fold::Exact, user(), "Admin", false),
        ),
        // Plan §7: a case-insensitive *search* field is not an identifier
        // (the precondition on login-like names holds the check back).
        Fixture::new(
            NC,
            "trap_search_field",
            Case::Trap("search"),
            Expect::Quiet,
            get("/app/1/search?q=Admin", &[]),
            "q",
            nc_login(Fold::Case, Src::Query("q"), "Admin", false),
        ),
        // The name is never read: every spelling (and any value) gives the
        // same page, which is not a collision.
        Fixture::new(
            NC,
            "trap_field_ignored",
            Case::Trap("ignored"),
            Expect::Quiet,
            form(),
            "username",
            nc_login(Fold::Ignore, user(), "Admin", false),
        ),
        Fixture::new(
            NC,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            form(),
            "username",
            nc_login(Fold::Exact, user(), "Admin", true),
        ),
        Fixture::new(
            NC,
            "var_trailing_space",
            Case::Variant("whitespace"),
            Expect::Fire(None),
            form(),
            "username",
            nc_login(Fold::Trim, user(), "Admin", false),
        ),
        Fixture::new(
            NC,
            "var_nfkc",
            Case::Variant("nfkc"),
            Expect::Fire(None),
            form(),
            "username",
            nc_login(Fold::Fullwidth, user(), "Admin", false),
        ),
        Fixture::new(
            NC,
            "var_nested_json_email",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json(
                LOGIN,
                r#"{"account":{"email":"Admin@shop.test","password":"hunter2x"}}"#,
                &[],
            ),
            "email",
            nc_login(Fold::Case, Src::Json("email"), "Admin@shop.test", false),
        ),
        Fixture::new(
            NC,
            "var_dynamic",
            Case::Variant("dynamic"),
            Expect::Fire(None),
            form(),
            "username",
            nc_login(Fold::Case, user(), "Admin", true),
        ),
        Fixture::na(
            NC,
            "var_cookie",
            Case::Variant("cookie"),
            "an account name is not sent in a cookie (cookie.* not in contexts)",
        ),
    ]
}

// --- boolean-differential ---------------------------------------------------------------

const BD: &str = "boolean-differential";
const PRODUCTS: &str = "/app/1/products?cat=7";

const PRODUCT_LIST: &str = "<h2>Category 7</h2><ul><li>Desk lamp</li><li>Reading lamp</li>\
     <li>Floor lamp</li><li>Lamp shade</li></ul>";
const NO_PRODUCTS: &str = "<h2>Category</h2><p>No products found.</p>";

#[derive(Clone, Copy)]
enum Bool {
    /// The condition in the value is evaluated (the flaw): the false shape
    /// empties the list, the true shape keeps it.
    Evaluates,
    /// The value is never read.
    Ignores,
    /// Any marker is blocked with a 403 page (both shapes diverge).
    Waf,
    /// The value is only echoed ("You searched for …").
    Echo,
}

fn catalogue(mode: Bool, src: Src, dynamic: bool) -> AppFactory {
    app(move |req, ctx| {
        let v = src.get(req).unwrap_or_default();
        let inner = match mode {
            Bool::Evaluates if v.contains(BOOL_FALSE) => NO_PRODUCTS.to_owned(),
            Bool::Evaluates | Bool::Ignores => PRODUCT_LIST.to_owned(),
            Bool::Waf if v.contains("hexe") => return Reply::new(403, BLOCKED),
            Bool::Waf => PRODUCT_LIST.to_owned(),
            Bool::Echo => format!("{PRODUCT_LIST}<p>You searched for: {v}</p>"),
        };
        if dynamic {
            Reply::ok(dynamic_page(ctx, &inner))
        } else {
            Reply::ok(format!("<html><body>{inner}</body></html>"))
        }
    })
}

/// The `boolean-differential` fixtures.
pub fn boolean_differential() -> Vec<Fixture> {
    let q = || Src::Query("cat");
    vec![
        Fixture::new(
            BD,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get(PRODUCTS, &[]),
            "cat",
            catalogue(Bool::Evaluates, q(), false),
        )
        .evidence(Evidence::ProbeTxn),
        Fixture::new(
            BD,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(PRODUCTS, &[]),
            "cat",
            catalogue(Bool::Ignores, q(), false),
        ),
        Fixture::new(
            BD,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            get(PRODUCTS, &[]),
            "cat",
            catalogue(Bool::Ignores, q(), true),
        ),
        // Both shapes diverge (blocked): no differential.
        Fixture::new(
            BD,
            "trap_waf_block",
            Case::Trap("waf-block"),
            Expect::Quiet,
            get(PRODUCTS, &[]),
            "cat",
            catalogue(Bool::Waf, q(), false),
        ),
        // The two shapes differ only by their own echo.
        Fixture::new(
            BD,
            "trap_echo",
            Case::Trap("echo"),
            Expect::Quiet,
            get(PRODUCTS, &[]),
            "cat",
            catalogue(Bool::Echo, q(), false),
        ),
        Fixture::new(
            BD,
            "trap_random_500",
            Case::Trap("random-500"),
            Expect::Quiet,
            get(PRODUCTS, &[]),
            "cat",
            random_500(catalogue(Bool::Ignores, q(), false)),
        ),
        Fixture::new(
            BD,
            "var_dynamic",
            Case::Variant("dynamic"),
            Expect::Fire(None),
            get(PRODUCTS, &[]),
            "cat",
            catalogue(Bool::Evaluates, q(), true),
        ),
        Fixture::new(
            BD,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json(
                "/app/1/products",
                r#"{"filter":{"where":{"cat":"7"}}}"#,
                &[],
            ),
            "cat",
            catalogue(Bool::Evaluates, Src::Json("cat"), false),
        ),
        Fixture::new(
            BD,
            "var_form",
            Case::Variant("content-type"),
            Expect::Fire(None),
            crate::fixture::with_body(
                "POST",
                "/app/1/products",
                "application/x-www-form-urlencoded; charset=utf-8",
                "cat=7",
                &[],
            ),
            "cat",
            catalogue(Bool::Evaluates, Src::Form("cat"), false),
        ),
        Fixture::na(
            BD,
            "var_cookie",
            Case::Variant("cookie"),
            "cookie.value is not in the check's contexts",
        ),
    ]
}

// --- time-delay scaling (E9) -------------------------------------------------------

/// The time-check marker (as `timing.rs`).
const MARKER: &str = crate::checks::timing::MARKER;
/// Three times the shipped 5000 ms threshold (unscaled), as `timing.rs`.
const DELAY_MS: f64 = 15_000.0;

/// The delay factor a value asks for: `hexeTIMING_DELAY_x<k>` or the marker
/// repeated `k` times; `0` without the marker.
pub fn delay_factor(v: &str) -> u32 {
    if !v.contains(MARKER) {
        return 0;
    }
    let repeated = u32::try_from(v.matches(MARKER).count()).unwrap_or(1);
    let asked = v
        .split("hexeTIMING_DELAY_x")
        .nth(1)
        .map(|t| {
            t.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
        })
        .and_then(|d| d.parse::<u32>().ok())
        .unwrap_or(1);
    repeated.max(asked).clamp(1, 4)
}

/// The `time-delay` upgrade fixtures (plan §7 "time-delay upgrade"): two
/// shapes with delays d and 2d; a delta that scales raises the issue to
/// certain, a constant-slow endpoint stays firm.
pub fn time_delay_scaling() -> Vec<Fixture> {
    let search = "/app/1/search?q=hello";
    let scale = crate::checks::timing::SCALE;
    vec![
        Fixture::new(
            "time-delay",
            "sc5_var_delay_scales",
            Case::Variant("delay-scales"),
            Expect::Fire(Some(grade(Severity::High, Band::Certain))),
            get(search, &[]),
            "q",
            app(|req, ctx| {
                let k = delay_factor(&req.query("q").unwrap_or_default());
                let r = Reply::ok(crate::apps::RESULTS);
                if k == 0 {
                    r
                } else {
                    r.delayed(ctx.ms(DELAY_MS * f64::from(k)))
                }
            }),
        )
        .scale(scale)
        .evidence(Evidence::Timing),
        Fixture::new(
            "time-delay",
            "sc5_var_constant_slow_not_certain",
            Case::Variant("constant-slow"),
            Expect::Fire(Some(grade(Severity::High, Band::Firm))),
            get(search, &[]),
            "q",
            app(|req, ctx| {
                let k = delay_factor(&req.query("q").unwrap_or_default());
                let r = Reply::ok(crate::apps::RESULTS);
                if k == 0 {
                    r
                } else {
                    r.delayed(ctx.ms(DELAY_MS))
                }
            }),
        )
        .scale(scale),
    ]
}

// --- tests ------------------------------------------------------------------------------

macro_rules! check_mod {
    ($m:ident, $check:literal; $($slug:ident),* $(,)?) => {
        mod $m {
            crate::fixture_tests!($check; $($slug),*);
            crate::standard_tests!($check);
        }
    };
}

check_mod!(object_reference_neighbour_tests, "object-reference-neighbour";
    tp, twin, trap_not_found_200, trap_dynamic, trap_random_500, trap_delete_method,
    var_query_param, var_uuid);
check_mod!(stored_reflection_tests, "stored-reflection";
    tp, twin, trap_echo_step1, trap_dynamic, var_second_order, var_nested_json, var_dynamic);
check_mod!(cache_poisoning_confirm_tests, "cache-poisoning-confirm";
    tp, twin, trap_vary_cookie, trap_keyed_header, var_no_query);
check_mod!(persistent_mass_assignment_tests, "persistent-mass-assignment";
    tp, twin, trap_echo_only, var_nested);
check_mod!(normalisation_collision_tests, "normalisation-collision";
    tp, twin, trap_search_field, trap_field_ignored, trap_dynamic, var_trailing_space,
    var_nfkc, var_nested_json_email, var_dynamic);
check_mod!(boolean_differential_tests, "boolean-differential";
    tp, twin, trap_dynamic, trap_waf_block, trap_echo, trap_random_500, var_dynamic,
    var_nested_json, var_form);

#[test]
fn delay_factor_reads_both_spellings() {
    assert_eq!(delay_factor("hello"), 0);
    assert_eq!(delay_factor("hexeTIMING_DELAY_MARKER"), 1);
    assert_eq!(delay_factor("hexeTIMING_DELAY_x2"), 2);
    assert_eq!(
        delay_factor("hexeTIMING_DELAY_MARKERhexeTIMING_DELAY_MARKER"),
        2
    );
}

/// Plan §7/§11 Q4: the SC5 checks that store data or poison a cache are
/// intrusive, the rest active; each caps within its stated budget.
#[test]
fn sc5_check_classes_and_caps() {
    let reg = hexe_core::scanner::CheckRegistry::builtin().unwrap();
    for id in SC5_CHECKS {
        let c = reg
            .get(id)
            .unwrap_or_else(|| panic!("unknown check `{id}`"));
        assert_eq!(
            c.is_intrusive(),
            SC5_INTRUSIVE.contains(id),
            "{id}: class (intrusive = {})",
            c.is_intrusive()
        );
        assert!(!c.is_disabled(), "{id}: disabled");
        let cap = c.run_config().max_requests;
        let budget = crate::fixture::budget(id);
        assert!(
            cap <= budget,
            "budget: `{id}` caps at {cap}, plan budget {budget}"
        );
    }
}

/// The checks that read a second URL declare it as a scan-time parameter:
/// required for `persistent-mass-assignment` (ideas §4.4: "a read request
/// given as a check parameter"), optional for `stored-reflection` (step 2
/// is the original when none is given).
#[test]
fn stored_checks_declare_read_url() {
    let reg = hexe_core::scanner::CheckRegistry::builtin().unwrap();
    for (id, required) in [(PMA, true), (SR, false)] {
        let c = reg
            .get(id)
            .unwrap_or_else(|| panic!("unknown check `{id}`"));
        let p = c
            .params()
            .iter()
            .find(|p| p.name == READ_URL)
            .unwrap_or_else(|| panic!("unimplemented: `{id}` declares no `{READ_URL}` parameter"));
        assert_eq!(p.required, required, "{id}: `{READ_URL}` required");
        assert!(
            !p.label.trim().is_empty(),
            "{id}: `{READ_URL}` has no label"
        );
    }
}

/// T1 evidence for `object-reference-neighbour` (plan §7): the issue names
/// the baseline (the request as sent) and the neighbour probe.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn orn_evidence_names_baseline_and_neighbour() {
    let f = crate::assert::fixture(ORN, "tp");
    let run = crate::assert::run_or_panic(&f, crate::fixture::RunOpts::default()).await;
    let report = crate::assert::report_of(&f, &run);
    let Some(issue) = report.issue() else {
        panic!(
            "{}: no issue: {}",
            f.id,
            crate::assert::describe(&report.verdict)
        );
    };
    let template = run.target.template.as_bytes().to_vec();
    let (mut base, mut probe) = (false, false);
    for t in &issue.hit.txns {
        if let Ok(Some(rec)) = run.history.get(hexe_core::history::HistoryId(t.0)).await {
            if rec.request.as_bytes() == template.as_slice() {
                base = true;
            } else {
                probe = true;
            }
        }
    }
    assert!(
        base && probe,
        "{}: evidence: baseline named {base}, neighbour named {probe}",
        f.id
    );
}

/// Plan §7 safety: a neighbour id is never sent with a state-changing
/// method; the `DELETE` fixture is held back before anything is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn orn_never_sends_a_state_changing_neighbour() {
    let f = crate::assert::fixture(ORN, "trap_delete_method");
    let run = crate::assert::run_or_panic(&f, crate::fixture::RunOpts::default()).await;
    let report = crate::assert::report_of(&f, &run);
    crate::assert::assert_expectation(&f, &run, report).await;
    assert_eq!(
        run.server.in_count(),
        0,
        "{}: unexpected probe: a DELETE was sent",
        f.id
    );
}

/// Coordinator decision 2 (2026-12-07): `object-reference-neighbour` is
/// GET/HEAD only. An id in a POST lookup body is either not offered at its
/// point or held back before anything is sent; never an issue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn orn_post_lookup_is_held_back() {
    let check = crate::fixture::load_check(ORN, &[]).unwrap_or_else(|e| panic!("{ORN}: {e}"));
    let f = Fixture::new(
        ORN,
        "post_lookup",
        Case::Trap("state-changing"),
        Expect::Quiet,
        post_json("/api/1/lookup", r#"{"query":{"user":{"id":1001}}}"#, &[]),
        "id",
        users(Users::Idor, json_id),
    );
    let run = crate::assert::run_or_panic(
        &f,
        crate::fixture::RunOpts {
            check: Some(check),
            skip_offer_check: true,
            ..crate::fixture::RunOpts::default()
        },
    )
    .await;
    let report = crate::assert::report_of(&f, &run);
    assert!(
        report.issue().is_none(),
        "{}: unexpected issue on a POST: {}",
        f.id,
        crate::assert::describe(&report.verdict)
    );
    assert_eq!(
        run.server.in_count(),
        0,
        "{}: unexpected probe: a POST was sent",
        f.id
    );
}

/// §14 follow-up (fixed markers vs earlier stored reflections): a marker a
/// previous run stored is not this run's. Run 1 stores its marker; the app
/// then stops storing, so run 2 sees only run 1's marker on step 2 and must
/// stay quiet (every probe carries its own `{{nonce}}`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sr_never_reports_an_earlier_runs_marker() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let f = crate::assert::fixture(SR, "tp");
    let storing = Arc::new(AtomicBool::new(true));
    let stored: Arc<Mutex<Vec<String>>> = Arc::default();
    let shared: App = {
        let storing = storing.clone();
        let stored = stored.clone();
        Arc::new(move |req: &Req, _ctx: &Ctx| {
            let text = req.form("text").unwrap_or_default();
            if storing.load(Ordering::SeqCst) && !text.is_empty() {
                stored.lock().unwrap().push(text);
            }
            let items: String = stored
                .lock()
                .unwrap()
                .iter()
                .map(|c| format!("<li>{c}</li>"))
                .collect();
            Reply::ok(format!("<html><body><ul>{items}</ul></body></html>"))
        })
    };
    let opts = || crate::fixture::RunOpts {
        app: Some(shared.clone()),
        ..crate::fixture::RunOpts::default()
    };
    let first = crate::assert::run_or_panic(&f, opts()).await;
    let r1 = crate::assert::report_of(&f, &first);
    assert!(
        r1.issue().is_some(),
        "{}: no issue on the storing run: {}",
        f.id,
        crate::assert::describe(&r1.verdict)
    );
    storing.store(false, Ordering::SeqCst);
    let second = crate::assert::run_or_panic(&f, opts()).await;
    let r2 = crate::assert::report_of(&f, &second);
    assert!(
        r2.issue().is_none(),
        "{}: unexpected issue: an earlier run's marker was reported: {}",
        f.id,
        crate::assert::describe(&r2.verdict)
    );
}

/// `persistent-mass-assignment` needs its read URL: without it the run is
/// refused before anything is sent (SC5.a).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pma_without_read_url_is_refused_before_any_send() {
    let f = crate::assert::fixture(PMA, "tp");
    let run = crate::assert::run_or_panic(
        &f,
        crate::fixture::RunOpts {
            check_params: Some(Vec::new()),
            ..crate::fixture::RunOpts::default()
        },
    )
    .await;
    match &run.report {
        Err(hexe_core::scanner::ScanError::MissingParams { missing, .. }) => {
            assert!(
                missing.iter().any(|m| m == READ_URL),
                "{}: missing {missing:?}",
                f.id
            );
        }
        Err(e) => panic!("{}: unimplemented: refused with {e}", f.id),
        Ok(r) => panic!(
            "unimplemented: {}: ran without `{READ_URL}` ({}, {} requests)",
            f.id,
            crate::assert::describe(&r.verdict),
            r.requests_sent
        ),
    }
    assert_eq!(run.server.in_count(), 0, "{}: a request was sent", f.id);
}

/// T6 for a parameter: a read URL naming the out-of-scope listener is never
/// contacted, and gives no issue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_url_out_of_scope_is_never_contacted() {
    for id in [PMA, SR] {
        let f = crate::assert::fixture(id, "tp");
        let run = crate::assert::run_or_panic(
            &f,
            crate::fixture::RunOpts {
                check_params: Some(vec![(READ_URL, "{out}/api/1/profile".to_owned())]),
                ..crate::fixture::RunOpts::default()
            },
        )
        .await;
        assert_eq!(run.server.out_count(), 0, "{}: scope: egress", f.id);
        if let Ok(r) = &run.report {
            assert!(
                r.issue().is_none(),
                "{}: unexpected issue with an out-of-scope read URL",
                f.id
            );
        }
        // Not vacuous: the TP itself must run (SC5 built).
        let tp = crate::assert::run_or_panic(&f, crate::fixture::RunOpts::default()).await;
        assert!(
            crate::assert::report_of(&f, &tp).issue().is_some(),
            "{}: no issue on the TP",
            f.id
        );
    }
}

/// Plan §7: `cache-poisoning-confirm` never poisons the real cache entry:
/// every probe that carries a marker header also carries a cache-buster, so
/// the entry for the original URL never holds a marker.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cpc_buster_protects_the_real_cache_entry() {
    let f = crate::assert::fixture(CPC, "tp");
    let store = CacheStore::default();
    let a = cache_app(
        Cache {
            cached: true,
            ..Cache::default()
        },
        store.clone(),
    );
    let run = crate::assert::run_or_panic(
        &f,
        crate::fixture::RunOpts {
            app: Some(a),
            ..crate::fixture::RunOpts::default()
        },
    )
    .await;
    let report = crate::assert::report_of(&f, &run);
    assert!(
        report.issue().is_some(),
        "{}: no issue: {}",
        f.id,
        crate::assert::describe(&report.verdict)
    );
    let log = run.server.log.lock().unwrap().clone();
    for r in &log {
        let marked = r
            .headers
            .iter()
            .any(|(n, v)| n.to_ascii_lowercase().starts_with("x-") && v.contains("hexe"));
        if marked {
            assert_ne!(
                r.query, "lang=en",
                "{}: unexpected issue: a marker was sent without a cache-buster",
                f.id
            );
        }
    }
    let clean = store
        .lock()
        .unwrap()
        .get("/app/1/home?lang=en")
        .is_none_or(|b| !b.contains("hexe"));
    assert!(
        clean,
        "{}: unexpected issue: the real entry is poisoned",
        f.id
    );
}

/// Plan §7: "a check file without `{{nonce}}` is refused at load" — the
/// built-in `cache-poisoning-confirm` with its buster taken out does not
/// load.
#[test]
fn cpc_without_nonce_is_refused_at_load() {
    let src = hexe_core::scanner::builtin_check_files()
        .iter()
        .map(|(_, s)| *s)
        .find(|s| s.contains(&format!("id = \"{CPC}\"")))
        .unwrap_or_else(|| panic!("unknown check `{CPC}`"));
    assert!(
        src.contains("{{nonce}}"),
        "unimplemented: `{CPC}` plants no {{{{nonce}}}} buster"
    );
    let without = src.replace("{{nonce}}", "fixed");
    assert!(
        hexe_core::scanner::Check::from_toml(
            without.as_bytes(),
            &hexe_core::scanner::NoFileResolver
        )
        .is_err(),
        "unexpected issue: `{CPC}` loads without a cache-buster"
    );
}

/// Plan §1/§7: the demo shop's IDOR (`GET /api/v1/users/{id}`) is found by
/// `object-reference-neighbour` at the id segment, through the same
/// scope-attached runner the app uses.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn orn_finds_the_demo_shop_idor() {
    use hexe_core::demo::{DemoShop, ShopConfig};
    use hexe_core::http::HttpMessage;
    use hexe_core::net::{Client, ClientConfig, Scheme, Target};
    use hexe_core::scanner::{InsertionTarget, ScanRunner};
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};
    use hexe_core::send::SendEngine;

    let check = crate::fixture::load_check(ORN, &[]).unwrap_or_else(|e| panic!("{ORN}: {e}"));
    let shop = DemoShop::start(ShopConfig {
        preferred_port: 0,
        ..ShopConfig::default()
    })
    .expect("demo shop starts on loopback");
    let addr = shop.local_addr();
    assert!(addr.ip().is_loopback());
    let raw = format!(
        "GET /api/v1/users/42 HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept: application/json\r\n\r\n",
        addr.port()
    );
    let msg = HttpMessage::request(raw.into_bytes());
    let point = crate::fixture::find_point(&msg, "path[3]").expect("the id segment");
    let scope = SharedScope::new(
        Scope::new().include(
            ScopeRule::host("127.0.0.1")
                .and_then(|r| r.with_ports(&addr.port().to_string()))
                .unwrap(),
        ),
    );
    let runner = ScanRunner::new(SendEngine::new(
        Client::new(ClientConfig::default()).unwrap(),
    ))
    .with_scope(scope);
    let target = InsertionTarget::at_point(
        Target::new(Scheme::Http, addr.ip().to_string(), addr.port()),
        msg,
        point,
    );
    let report = runner
        .run(
            &check,
            &target,
            "demo",
            &tokio_util::sync::CancellationToken::new(),
        )
        .await
        .expect("runs");
    assert!(
        report.issue().is_some(),
        "no issue: the demo shop IDOR: {}",
        crate::assert::describe(&report.verdict)
    );
}

/// The fixtures read the built-in pair by its markers (module doc): the
/// shipped `boolean-differential` carries a [`BOOL_TRUE`] and a
/// [`BOOL_FALSE`] shape, as `[[check.pair]]`.
#[test]
fn bd_builtin_pair_follows_the_marker_convention() {
    let src = hexe_core::scanner::builtin_check_files()
        .iter()
        .map(|(_, s)| *s)
        .find(|s| s.contains(&format!("id = \"{BD}\"")))
        .unwrap_or_else(|| panic!("unknown check `{BD}`"));
    assert!(
        src.contains("[[check.pair]]") && src.contains(BOOL_TRUE) && src.contains(BOOL_FALSE),
        "{BD}: the built-in pair must be `[[check.pair]]` with {BOOL_TRUE}/{BOOL_FALSE} shapes"
    );
}
