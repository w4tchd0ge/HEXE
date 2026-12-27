//! The Acme demo shop's routes: a pure, synchronous `request → response`.
//!
//! [`respond`] reads one complete request and the per-instance
//! [`ShopState`] (sessions and form tokens) and builds a [`Response`]. It
//! does no I/O, reads no clock and draws no randomness: the same requests in
//! the same order give the same bytes on every run (the `Date` header is
//! added by the server). All data is fixed, fictional and in memory.
//!
//! Four flaws are planted on purpose, each a deliberate, safe behaviour of
//! this local server (tutorial brief §2):
//!
//! 1. `GET /api/v1/export` answers `500` with a fixed, fictional stack trace.
//! 2. `POST /api/v1/cart` accepts a negative `qty` (`{"ok": true, "items": -3}`).
//! 3. `GET /search?q=` places `q` **unescaped** in the page (capped at
//!    [`MAX_REFLECTED`] bytes; the page's CSP keeps a browser from running it).
//! 4. `GET /api/v1/users/{id}` returns other customers' records without an
//!    authorisation check ([`FOREIGN_ACCOUNT_MARKERS`]).
//!
//! The routes of the full example project ([`annex`]) plant more, each
//! listed there. Nothing else is meant to be wrong: every other value placed
//! in a page is HTML-escaped and every JSON string is serialised by
//! `serde_json`.

use std::collections::VecDeque;

use serde_json::{json, Value};

use crate::http::HttpMessage;
use crate::net::h1;

mod annex;

/// The support chat's address: the server answers its WebSocket upgrade.
pub const SUPPORT_SOCKET: &[u8] = b"/ws/support";

/// The shop's `Server` header.
pub const SERVER: &str = "shopd/2.4";

/// Bytes of `q` the search page reflects; the rest is cut.
pub const MAX_REFLECTED: usize = 256;

/// The signed-in customer (`Ada Demo`).
pub const OWN_USER: u32 = 42;

/// The credentials the login form accepts.
pub const LOGIN_USER: &str = "ada";
/// The password the login form accepts.
pub const LOGIN_PASSWORD: &str = "demo";

/// The `prefs` cookie set at login: base64 of `{"theme":"light"}`, so the
/// Cast Settings pane has something to decode.
pub const PREFS_COOKIE: &str = "eyJ0aGVtZSI6ImxpZ2h0In0=";

/// Strings that only appear in a record of a customer other than
/// [`OWN_USER`]: a recorded `200` holding one of them means "read an account
/// you should not" (practice task, tour-demo note §9).
pub const FOREIGN_ACCOUNT_MARKERS: &[&str] = &[
    "\"account\":\"acme-40\"",
    "\"account\":\"acme-41\"",
    "\"account\":\"acme-43\"",
    "\"account\":\"acme-44\"",
    "\"account\":\"acme-45\"",
];

/// The fixed trace `GET /api/v1/export` prints (flaw 1). Fictional: no real
/// path, version or secret.
pub const EXPORT_TRACE: &str = "Traceback (most recent call last):\n  \
File \"shopd/app.py\", line 212, in dispatch\n    return handler(request)\n  \
File \"shopd/export.py\", line 41, in export\n    return render_csv(rows, request.args)\n  \
File \"shopd/export.py\", line 88, in render_csv\n    start = parse_range(args[\"from\"])\n\
ValueError: unsupported range\n";

/// Sessions kept per instance; the oldest is forgotten first.
const MAX_SESSIONS: usize = 64;

/// The page policy: nothing runs, only the shop's own stylesheet and images
/// load (tour-demo note §4, browser hardening). `default-src` does not
/// cover `base-uri`, `form-action` or `frame-ancestors`, so they are named:
/// markup injected through the planted `/search` reflection can neither
/// re-point the page's relative links (`<base>`), nor post a form off the
/// machine, and no other page can frame the shop.
pub(crate) const CSP: &str = "default-src 'none'; style-src 'self'; img-src 'self'; \
base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

const INDEX_HTML: &str = include_str!("assets/index.html");
const APP_JS: &str = include_str!("assets/app.js");
const SITE_CSS: &str = include_str!("assets/site.css");

const HTML: &str = "text/html; charset=utf-8";
const JSON: &str = "application/json";

/// One signed-in browser.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Session {
    sid: String,
    /// The profile form's current token; consumed by a successful save.
    csrf: Option<String>,
}

/// Per-instance state: sessions and form tokens, from counters so every run
/// issues the same values (`sid=demo-0001`, `t-0001-0001`, …).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShopState {
    sessions: VecDeque<Session>,
    next_sid: u32,
    next_token: u32,
    /// The last search term (cut at [`MAX_REFLECTED`]): `/recent` shows it
    /// again (SC5, the `stored-reflection` practice task: a value
    /// stored by one request and shown by another).
    last_search: Option<Vec<u8>>,
}

impl ShopState {
    /// A fresh shop: nobody signed in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets every session and restarts the counters.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Signs a browser in; returns its new session id.
    fn sign_in(&mut self) -> String {
        self.next_sid = self.next_sid.wrapping_add(1);
        let sid = format!("demo-{:04}", self.next_sid);
        if self.sessions.len() >= MAX_SESSIONS {
            self.sessions.pop_front();
        }
        self.sessions.push_back(Session {
            sid: sid.clone(),
            csrf: None,
        });
        sid
    }

    fn session_mut(&mut self, sid: Option<&str>) -> Option<&mut Session> {
        let sid = sid?;
        self.sessions.iter_mut().find(|s| s.sid == sid)
    }

    /// Issues a new profile-form token for `sid` (the old one goes stale).
    fn issue_token(&mut self, sid: &str) -> Option<String> {
        self.next_token = self.next_token.wrapping_add(1);
        let n = self.next_token;
        let tail = sid.strip_prefix("demo-").unwrap_or(sid).to_owned();
        let session = self.session_mut(Some(sid))?;
        let token = format!("t-{n:04}-{tail}");
        session.csrf = Some(token.clone());
        Some(token)
    }
}

/// A response before serialisation; the server adds `Date`, `Content-Length`
/// and the connection headers ([`Response::to_bytes`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// Status code.
    pub status: u16,
    /// `Content-Type`, if the response has a body type.
    pub content_type: Option<&'static str>,
    /// Further headers in order (`Location`, `Set-Cookie`, …).
    pub headers: Vec<(&'static str, String)>,
    /// The body.
    pub body: Vec<u8>,
}

impl Response {
    /// A response with a body of `content_type`.
    pub fn new(status: u16, content_type: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type: Some(content_type),
            headers: Vec::new(),
            body: body.into(),
        }
    }

    /// Adds a header.
    pub fn with(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    /// A small HTML page with a title and one escaped paragraph.
    pub fn page(status: u16, title: &str, text: &str) -> Self {
        Self::new(
            status,
            HTML,
            layout(title, &format!("<p>{}</p>", escape(text))),
        )
    }

    /// The answer when a route handler panicked.
    pub fn internal_error() -> Self {
        Self::page(500, "Server error", "The shop hit an internal error.")
    }

    /// The status line's reason phrase.
    pub fn reason(&self) -> &'static str {
        reason(self.status)
    }

    /// The response on the wire. `head_only` drops the body (a `HEAD`
    /// request) but keeps its `Content-Length`; `close` adds
    /// `Connection: close`. Header values come from code, but CR, LF and
    /// other control bytes are dropped anyway so no value can split the head.
    pub fn to_bytes(&self, date: &str, head_only: bool, close: bool) -> Vec<u8> {
        let mut out = Vec::with_capacity(256 + self.body.len());
        out.extend_from_slice(format!("HTTP/1.1 {} {}\r\n", self.status, self.reason()).as_bytes());
        push_header(&mut out, "Server", SERVER);
        push_header(&mut out, "Date", date);
        if let Some(ct) = self.content_type {
            push_header(&mut out, "Content-Type", ct);
        }
        push_header(&mut out, "Content-Length", &self.body.len().to_string());
        push_header(&mut out, "X-Content-Type-Options", "nosniff");
        push_header(&mut out, "Content-Security-Policy", CSP);
        for (name, value) in &self.headers {
            push_header(&mut out, name, value);
        }
        if close {
            push_header(&mut out, "Connection", "close");
        }
        out.extend_from_slice(b"\r\n");
        if !head_only {
            out.extend_from_slice(&self.body);
        }
        out
    }
}

fn push_header(out: &mut Vec<u8>, name: &str, value: &str) {
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(b": ");
    out.extend(value.bytes().filter(|b| !b.is_ascii_control()));
    out.extend_from_slice(b"\r\n");
}

/// Reason phrases for the statuses the shop sends.
fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        301 => "Moved Permanently",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        421 => "Misdirected Request",
        422 => "Unprocessable Content",
        426 => "Upgrade Required",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Unknown",
    }
}

/// A catalogue entry.
struct Product {
    sku: &'static str,
    name: &'static str,
    cat: &'static str,
    /// Price in cents.
    cents: u32,
}

const PRODUCTS: &[Product] = &[
    Product {
        sku: "A-1001",
        name: "Trail boots",
        cat: "shoes",
        cents: 8900,
    },
    Product {
        sku: "A-1002",
        name: "City sneakers",
        cat: "shoes",
        cents: 5900,
    },
    Product {
        sku: "A-1003",
        name: "Hexe boots",
        cat: "shoes",
        cents: 12000,
    },
    Product {
        sku: "B-2001",
        name: "Rain jacket",
        cat: "coats",
        cents: 7500,
    },
    Product {
        sku: "B-2002",
        name: "Wool coat",
        cat: "coats",
        cents: 15900,
    },
    Product {
        sku: "C-3001",
        name: "Canvas bag",
        cat: "accessories",
        cents: 3500,
    },
];

/// Search results per page.
const PAGE_SIZE: usize = 2;

/// A customer record.
struct User {
    id: u32,
    name: &'static str,
    email: &'static str,
    since: &'static str,
}

const USERS: &[User] = &[
    User {
        id: 40,
        name: "Grace Example",
        email: "grace@example.com",
        since: "2024-02-11",
    },
    User {
        id: 41,
        name: "Linus Example",
        email: "linus@example.com",
        since: "2024-06-30",
    },
    User {
        id: OWN_USER,
        name: "Ada Demo",
        email: "ada.demo@example.com",
        since: "2025-03-14",
    },
    User {
        id: 43,
        name: "Alan Example",
        email: "alan@example.com",
        since: "2025-05-02",
    },
    User {
        id: 44,
        name: "Edsger Example",
        email: "edsger@example.com",
        since: "2025-09-21",
    },
    User {
        id: 45,
        name: "Barbara Example",
        email: "barbara@example.com",
        since: "2026-01-08",
    },
];

/// The administrator's id: reading it is refused (`403`).
const ADMIN_USER: u32 = 1;

/// The parts of a request the routes look at.
struct Req<'a> {
    method: &'a [u8],
    path: &'a [u8],
    query: &'a [u8],
    msg: &'a HttpMessage,
}

impl Req<'_> {
    fn param(&self, name: &str) -> Option<Vec<u8>> {
        form_value(self.query, name)
    }

    fn cookie(&self, name: &str) -> Option<String> {
        self.msg.headers_named("cookie").find_map(|h| {
            self.msg
                .span_bytes(h.value)
                .split(|b| *b == b';')
                .find_map(|pair| {
                    let pair = pair.trim_ascii();
                    let eq = pair.iter().position(|b| *b == b'=')?;
                    let (n, v) = (pair.get(..eq)?, pair.get(eq + 1..)?);
                    (n == name.as_bytes()).then(|| String::from_utf8_lossy(v).into_owned())
                })
        })
    }

    fn body(&self) -> Vec<u8> {
        h1::decoded_body(self.msg)
    }
}

/// Answers one complete request. `port` is the shop's own port: a request
/// whose `Host` is not `127.0.0.1:<port>` is refused with `421` (no
/// DNS-rebinding page). `HEAD` is answered like `GET` (the server drops the
/// body).
pub fn respond(msg: &HttpMessage, state: &mut ShopState, port: u16) -> Response {
    let Some(line) = msg.request_line() else {
        return Response::page(400, "Bad request", "The request line is malformed.");
    };
    let method = msg.span_bytes(line.method);
    let Some(target) = line.target.map(|t| msg.span_bytes(t)) else {
        return Response::page(400, "Bad request", "The request has no target.");
    };
    let own_host = format!("127.0.0.1:{port}");
    let mut hosts = msg.headers_named("host");
    let host = match (hosts.next(), hosts.next()) {
        (Some(h), None) => msg.span_bytes(h.value).trim_ascii(),
        _ => return Response::page(400, "Bad request", "Send exactly one Host header."),
    };
    // Absolute form (`http://127.0.0.1:9000/path`) names the host as well.
    let origin_form = match strip_absolute(target) {
        Some((authority, rest)) => {
            if !authority.eq_ignore_ascii_case(own_host.as_bytes()) {
                return misdirected(&own_host);
            }
            rest
        }
        None => target,
    };
    if !host.eq_ignore_ascii_case(own_host.as_bytes()) {
        return misdirected(&own_host);
    }
    let (path, query) = match origin_form.iter().position(|b| *b == b'?') {
        Some(q) => (
            origin_form.get(..q).unwrap_or(b""),
            origin_form.get(q + 1..).unwrap_or(b""),
        ),
        None => (origin_form, &b""[..]),
    };
    let method = if method == b"HEAD" {
        &b"GET"[..]
    } else {
        method
    };
    let req = Req {
        method,
        path,
        query,
        msg,
    };
    route(&req, state)
}

/// What the support chat answers to one message.
pub(super) fn chat_answer(message: &[u8]) -> String {
    let v: Value = serde_json::from_slice(message).unwrap_or(Value::Null);
    let text = v.get("text").and_then(Value::as_str).unwrap_or("");
    match v.get("type").and_then(Value::as_str) {
        Some("hello") => json!({ "type": "hello", "agent": "Example Bot", "queue": 0 }),
        Some("bye") => json!({ "type": "bye", "ticket": "T-0042" }),
        Some("message") if text.contains("ORD-") => {
            json!({ "type": "message", "text": "It left the warehouse yesterday." })
        }
        Some("message") => json!({ "type": "message", "text": "Somebody will write to you." }),
        _ => json!({ "type": "error", "text": "say hello first" }),
    }
    .to_string()
}

fn misdirected(own: &str) -> Response {
    Response::page(
        421,
        "Misdirected request",
        &format!("This shop only answers to http://{own}/."),
    )
}

/// `http://authority/rest` → `(authority, /rest)`.
fn strip_absolute(target: &[u8]) -> Option<(&[u8], &[u8])> {
    let lower = target.get(..7)?.to_ascii_lowercase();
    if lower != b"http://" {
        return None;
    }
    let rest = target.get(7..)?;
    let end = rest
        .iter()
        .position(|b| *b == b'/' || *b == b'?')
        .unwrap_or(rest.len());
    let authority = rest.get(..end)?;
    let tail = rest.get(end..)?;
    Some((authority, if tail.is_empty() { b"/" } else { tail }))
}

fn route(req: &Req<'_>, state: &mut ShopState) -> Response {
    let m = req.method;
    match req.path {
        b"/" | b"/index.html" => only_get(m, || Response::new(200, HTML, INDEX_HTML)),
        b"/static/app.js" => only_get(m, || Response::new(200, "text/javascript", APP_JS)),
        b"/static/site.css" => only_get(m, || Response::new(200, "text/css", SITE_CSS)),
        b"/login" => match m {
            b"GET" => login_page(None),
            b"POST" => login(req, state),
            _ => not_allowed("GET, HEAD, POST"),
        },
        b"/account" => only_get(m, || account(req, state)),
        b"/account/profile" => match m {
            b"GET" => profile_form(req, state),
            b"POST" => profile_save(req, state),
            _ => not_allowed("GET, HEAD, POST"),
        },
        b"/recent" => only_get(m, || recent(state)),
        b"/products" => only_get(m, || products(req)),
        b"/search" => only_get(m, || {
            if let Some(q) = req.param("q").filter(|q| !q.is_empty()) {
                state.last_search = Some(cap(&q, MAX_REFLECTED).to_vec());
            }
            search(req)
        }),
        b"/api/v1/cart" => match m {
            b"GET" => Response::new(
                200,
                JSON,
                r#"{"items":[{"sku":"A-1001","name":"Trail boots","qty":1,"price":"89.00"}],"count":1,"total":"89.00"}"#,
            ),
            b"POST" => add_to_cart(req),
            _ => not_allowed("GET, HEAD, POST"),
        },
        b"/api/v1/orders" => only_get(m, orders),
        b"/api/v1/export" => only_get(m, || {
            Response::new(500, "text/plain; charset=utf-8", EXPORT_TRACE)
        }),
        b"/admin" => only_get(m, || {
            Response::page(
                401,
                "Sign in required",
                "The admin area needs an administrator.",
            )
            .with("WWW-Authenticate", "Basic realm=\"acme admin\"")
        }),
        p => {
            if let Some(sku) = p.strip_prefix(b"/products/") {
                return only_get(m, || product(sku));
            }
            if let Some(id) = p.strip_prefix(b"/api/v1/users/") {
                return user(m, id, req);
            }
            annex::route(req, state).unwrap_or_else(not_found)
        }
    }
}

fn only_get(method: &[u8], f: impl FnOnce() -> Response) -> Response {
    if method == b"GET" {
        f()
    } else {
        not_allowed("GET, HEAD")
    }
}

fn not_allowed(allow: &str) -> Response {
    Response::page(
        405,
        "Method not allowed",
        "This page does not take that method.",
    )
    .with("Allow", allow)
}

fn not_found() -> Response {
    Response::page(404, "Not found", "There is no such page in the shop.")
}

fn json_error(status: u16, message: &str) -> Response {
    let body = json!({ "ok": false, "error": message }).to_string();
    Response::new(status, JSON, body)
}

// ---- pages ----------------------------------------------------------------

fn login_page(error: Option<&str>) -> Response {
    let error = error
        .map(|e| format!("<p class=\"error\">{}</p>", escape(e)))
        .unwrap_or_default();
    let body = format!(
        "{error}<form class=\"login\" action=\"/login\" method=\"post\">\
<input name=\"user\" placeholder=\"User\"><input name=\"pass\" type=\"password\" placeholder=\"Password\">\
<button>Sign in</button></form>"
    );
    Response::new(200, HTML, layout("Sign in", &body))
}

/// `POST /login`: the demo credentials sign in (`302 /account` + cookies).
fn login(req: &Req<'_>, state: &mut ShopState) -> Response {
    let body = req.body();
    let user = form_value(&body, "user").unwrap_or_default();
    let pass = form_value(&body, "pass").unwrap_or_default();
    if user != LOGIN_USER.as_bytes() || pass != LOGIN_PASSWORD.as_bytes() {
        return login_page(Some("Wrong user name or password."));
    }
    let sid = state.sign_in();
    Response {
        status: 302,
        // An empty body still names its type (QA-1704).
        content_type: Some(REDIRECT_TYPE),
        headers: Vec::new(),
        body: Vec::new(),
    }
    .with("Location", "/account")
    .with(
        "Set-Cookie",
        format!("sid={sid}; Path=/; HttpOnly; SameSite=Strict"),
    )
    .with(
        "Set-Cookie",
        format!("prefs={PREFS_COOKIE}; Path=/; SameSite=Strict"),
    )
}

/// The type a 302's empty body declares (QA-1704: every answer has one).
const REDIRECT_TYPE: &str = "text/plain; charset=utf-8";

fn redirect_to_login() -> Response {
    Response {
        status: 302,
        content_type: Some(REDIRECT_TYPE),
        headers: Vec::new(),
        body: Vec::new(),
    }
    .with("Location", "/login")
}

fn signed_in(req: &Req<'_>, state: &mut ShopState) -> Option<String> {
    let sid = req.cookie("sid")?;
    state.session_mut(Some(&sid)).map(|s| s.sid.clone())
}

fn account(req: &Req<'_>, state: &mut ShopState) -> Response {
    if signed_in(req, state).is_none() {
        return redirect_to_login();
    }
    let me = USERS.iter().find(|u| u.id == OWN_USER);
    let (name, email) = me.map(|u| (u.name, u.email)).unwrap_or(("", ""));
    let body = format!(
        "<p>Signed in as <strong>{}</strong> ({}).</p>\
<p><a href=\"/account/profile\">Edit profile</a> · <a href=\"/api/v1/orders\">Orders</a></p>\
<ul id=\"orders\"></ul>",
        escape(name),
        escape(email)
    );
    Response::new(200, HTML, layout("Your account", &body))
}

/// `GET /account/profile`: a form with a fresh one-time token (the group
/// capture demo: the token has to be carried from this answer to the save).
fn profile_form(req: &Req<'_>, state: &mut ShopState) -> Response {
    let Some(sid) = signed_in(req, state) else {
        return redirect_to_login();
    };
    let token = state.issue_token(&sid).unwrap_or_default();
    let body = format!(
        "<form class=\"profile\" action=\"/account/profile\" method=\"post\">\
<input type=\"hidden\" name=\"csrf\" value=\"{}\">\
<input name=\"display_name\" value=\"Ada Demo\"><button>Save</button></form>",
        escape(&token)
    );
    Response::new(200, HTML, layout("Edit profile", &body))
}

/// `POST /account/profile`: saves only with the current token, which it
/// then consumes; a stale or missing token is `403 token expired`.
fn profile_save(req: &Req<'_>, state: &mut ShopState) -> Response {
    let Some(sid) = signed_in(req, state) else {
        return redirect_to_login();
    };
    let body = req.body();
    let sent = form_value(&body, "csrf");
    let Some(session) = state.session_mut(Some(&sid)) else {
        return redirect_to_login();
    };
    let valid = match (&session.csrf, &sent) {
        (Some(current), Some(sent)) => current.as_bytes() == sent.as_slice(),
        _ => false,
    };
    if !valid {
        return Response::page(403, "Token expired", "token expired");
    }
    session.csrf = None;
    let name = form_value(&body, "display_name").unwrap_or_default();
    let name = String::from_utf8_lossy(cap(&name, 64)).into_owned();
    Response::page(
        200,
        "Profile saved",
        &format!("Saved. Display name: {name}"),
    )
}

/// `GET /recent`: the last search term, stored by `/search` and shown
/// here (escaped): a value one request stores and another shows (SC5, the
/// `stored-reflection` practice task).
fn recent(state: &ShopState) -> Response {
    let body = match state.last_search.as_deref() {
        Some(q) => format!(
            "<p>Your last search: <strong>{}</strong></p>",
            escape(&String::from_utf8_lossy(q))
        ),
        None => "<p class=\"muted\">No searches yet.</p>".to_owned(),
    };
    Response::new(200, HTML, layout("Recent searches", &body))
}

fn products(req: &Req<'_>) -> Response {
    let cat = req.param("cat").unwrap_or_default();
    let rows: Vec<&Product> = PRODUCTS
        .iter()
        .filter(|p| cat.is_empty() || p.cat.as_bytes() == cat.as_slice())
        .collect();
    let title = if cat.is_empty() {
        "All products".to_owned()
    } else {
        format!("Products: {}", String::from_utf8_lossy(cap(&cat, 32)))
    };
    Response::new(200, HTML, layout(&title, &product_table(&rows)))
}

fn product(sku: &[u8]) -> Response {
    let Some(p) = PRODUCTS.iter().find(|p| p.sku.as_bytes() == sku) else {
        return not_found();
    };
    let body = format!(
        "<p>{} · <span class=\"muted\">{}</span></p><p class=\"price\">{}</p>\
<p><button data-sku=\"{}\">Add to cart</button></p>",
        escape(p.name),
        escape(p.sku),
        price(p.cents),
        escape(p.sku)
    );
    Response::new(200, HTML, layout(p.name, &body))
}

/// `GET /search?q=&sort=&page=`. **Flaw 3:** `q` is placed in the page as
/// received (percent-decoded, cut at [`MAX_REFLECTED`] bytes), unescaped;
/// `sort` and `page` are validated.
fn search(req: &Req<'_>) -> Response {
    let q = req.param("q").unwrap_or_default();
    let q = cap(&q, MAX_REFLECTED);
    let by_price = req.param("sort").as_deref() == Some(b"price");
    let page = req
        .param("page")
        .and_then(|p| std::str::from_utf8(&p).ok()?.parse::<usize>().ok())
        .filter(|p| (1..=99).contains(p))
        .unwrap_or(1);
    let needle = q.to_ascii_lowercase();
    let needle = needle.trim_ascii();
    let mut hits: Vec<&Product> = PRODUCTS
        .iter()
        .filter(|p| {
            needle.is_empty()
                || contains(&p.name.to_ascii_lowercase().into_bytes(), needle)
                || contains(p.cat.as_bytes(), needle)
                || needle
                    .split(|b| *b == b' ')
                    .filter(|w| !w.is_empty())
                    .all(|w| contains(&p.name.to_ascii_lowercase().into_bytes(), w))
        })
        .collect();
    if by_price {
        hits.sort_by_key(|p| p.cents);
    } else {
        hits.sort_by_key(|p| p.name);
    }
    let total = hits.len();
    let shown: Vec<&Product> = hits
        .into_iter()
        .skip((page - 1).saturating_mul(PAGE_SIZE))
        .take(PAGE_SIZE)
        .collect();
    let mut body = Vec::new();
    body.extend_from_slice(b"<p>Results for ");
    body.extend_from_slice(q); // the planted reflection: not escaped
    body.extend_from_slice(b"</p>");
    body.extend_from_slice(
        format!(
            "<p class=\"muted\">{total} found · page {page} · sorted by {}</p>",
            if by_price { "price" } else { "name" }
        )
        .as_bytes(),
    );
    body.extend_from_slice(product_table(&shown).as_bytes());
    let mut page_html = layout_head("Search");
    page_html.extend_from_slice(&body);
    page_html.extend_from_slice(LAYOUT_TAIL.as_bytes());
    Response::new(200, HTML, page_html)
}

// ---- API ------------------------------------------------------------------

/// `POST /api/v1/cart`. **Flaw 2:** any whole `qty` other than 0 is
/// accepted, negative included; the answer echoes it. Stateless, so every
/// attempt with the same body answers the same.
fn add_to_cart(req: &Req<'_>) -> Response {
    let body = req.body();
    let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(&body) else {
        return json_error(400, "send a JSON object");
    };
    if !matches!(obj.get("sku"), Some(Value::String(_))) {
        return json_error(400, "sku is missing");
    }
    let qty = match obj.get("qty").and_then(Value::as_i64) {
        Some(q) if q != 0 => q,
        _ => return json_error(400, "qty must be a whole number other than 0"),
    };
    Response::new(201, JSON, format!("{{\"ok\": true, \"items\": {qty}}}"))
}

fn orders() -> Response {
    let list: Vec<Value> = [
        ("ORD-7001", "2026-09-02", "delivered", "148.00"),
        ("ORD-7002", "2026-09-19", "delivered", "59.00"),
        ("ORD-7003", "2026-10-04", "returned", "75.00"),
        ("ORD-7004", "2026-10-21", "delivered", "35.00"),
        ("ORD-7005", "2026-11-03", "shipped", "120.00"),
        ("ORD-7006", "2026-11-12", "processing", "159.00"),
    ]
    .iter()
    .map(|(id, date, status, total)| {
        json!({ "id": id, "user": OWN_USER, "date": date, "status": status, "total": total, "currency": "EUR" })
    })
    .collect();
    let body = json!({ "orders": list, "count": 6 }).to_string();
    Response::new(200, JSON, body)
}

fn user_record(u: &User, name: Option<&str>) -> String {
    json!({
        "id": u.id,
        "account": format!("acme-{}", u.id),
        "name": name.unwrap_or(u.name),
        "email": u.email,
        "role": "customer",
        "since": u.since,
    })
    .to_string()
}

/// `/api/v1/users/{id}`. **Flaw 4:** `GET` returns any customer's record
/// without checking who asks; only the administrator (`1`) is refused.
/// `PUT` is checked (own record only); `DELETE` never deletes.
fn user(method: &[u8], id: &[u8], req: &Req<'_>) -> Response {
    let id = std::str::from_utf8(id)
        .ok()
        .filter(|s| !s.is_empty() && s.len() <= 9 && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u32>().ok());
    let Some(id) = id else {
        return json_error(404, "no such user");
    };
    if id == ADMIN_USER {
        return json_error(403, "forbidden");
    }
    let Some(u) = USERS.iter().find(|u| u.id == id) else {
        return json_error(404, "no such user");
    };
    match method {
        b"GET" => Response::new(200, JSON, user_record(u, None)),
        b"PUT" => {
            if id != OWN_USER {
                return json_error(403, "you can only change your own account");
            }
            let body = req.body();
            let name = match serde_json::from_slice::<Value>(&body) {
                Ok(Value::Object(obj)) => match obj.get("name") {
                    Some(Value::String(n)) if !n.is_empty() && n.len() <= 64 => n.clone(),
                    _ => return json_error(400, "name must be 1 to 64 bytes of text"),
                },
                _ => return json_error(400, "send a JSON object"),
            };
            Response::new(200, JSON, user_record(u, Some(&name)))
        }
        b"DELETE" => Response::new(
            200,
            JSON,
            r#"{"deleted": false, "reason": "demo accounts cannot be deleted"}"#,
        ),
        _ => not_allowed("GET, HEAD, PUT, DELETE"),
    }
}

// ---- helpers --------------------------------------------------------------

const LAYOUT_TAIL: &str = "</main>\n</body>\n</html>\n";

fn layout_head(title: &str) -> Vec<u8> {
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
<title>{t} · Acme demo shop</title>\n<link rel=\"stylesheet\" href=\"/static/site.css\">\n</head>\n<body>\n\
<header><h1>Acme demo shop</h1><nav><a href=\"/\">Home</a> <a href=\"/account\">Account</a></nav></header>\n\
<main><h2>{t}</h2>\n",
        t = escape(title)
    )
    .into_bytes()
}

fn layout(title: &str, body: &str) -> Vec<u8> {
    let mut out = layout_head(title);
    out.extend_from_slice(body.as_bytes());
    out.extend_from_slice(LAYOUT_TAIL.as_bytes());
    out
}

fn product_table(rows: &[&Product]) -> String {
    let mut out =
        String::from("<table class=\"products\"><tr><th>Item</th><th>SKU</th><th>Price</th></tr>");
    for p in rows {
        out.push_str(&format!(
            "<tr><td><a href=\"/products/{sku}\">{name}</a></td><td>{sku}</td><td class=\"price\">{price}</td></tr>",
            sku = escape(p.sku),
            name = escape(p.name),
            price = price(p.cents)
        ));
    }
    out.push_str("</table>");
    out
}

fn price(cents: u32) -> String {
    format!("{}.{:02} EUR", cents / 100, cents % 100)
}

/// HTML-escapes text for element content and quoted attributes.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// The first `max` bytes of `b`.
fn cap(b: &[u8], max: usize) -> &[u8] {
    b.get(..max).unwrap_or(b)
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

/// The first value of `name` in an `application/x-www-form-urlencoded`
/// string (query or form body), percent-decoded, `+` as space.
pub(crate) fn form_value(s: &[u8], name: &str) -> Option<Vec<u8>> {
    s.split(|b| *b == b'&').find_map(|pair| {
        let eq = pair.iter().position(|b| *b == b'=');
        let (n, v) = match eq {
            Some(i) => (pair.get(..i)?, pair.get(i + 1..)?),
            None => (pair, &b""[..]),
        };
        (percent_decode(n) == name.as_bytes()).then(|| percent_decode(v))
    })
}

/// Percent-decodes `s` (`+` → space); malformed escapes stay as written.
pub(crate) fn percent_decode(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while let Some(&b) = s.get(i) {
        match b {
            b'%' => {
                let hex = s
                    .get(i + 1..i + 3)
                    .and_then(|h| std::str::from_utf8(h).ok());
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(v) => {
                        out.push(v);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    const PORT: u16 = 9000;

    fn get(path: &str) -> HttpMessage {
        HttpMessage::request(
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\n\r\n").into_bytes(),
        )
    }

    fn with_body(method: &str, path: &str, extra: &str, body: &str) -> HttpMessage {
        HttpMessage::request(
            format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .into_bytes(),
        )
    }

    fn ask(msg: &HttpMessage, state: &mut ShopState) -> Response {
        respond(msg, state, PORT)
    }

    fn text(r: &Response) -> String {
        String::from_utf8_lossy(&r.body).into_owned()
    }

    fn header<'a>(r: &'a Response, name: &str) -> Vec<&'a str> {
        r.headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .collect()
    }

    #[test]
    fn static_routes_and_statuses() {
        let mut s = ShopState::new();
        for (path, status, ct) in [
            ("/", 200, HTML),
            ("/static/app.js", 200, "text/javascript"),
            ("/static/site.css", 200, "text/css"),
            ("/login", 200, HTML),
            ("/products?cat=shoes", 200, HTML),
            ("/products/A-1001", 200, HTML),
            ("/products/Z-0000", 404, HTML),
            ("/api/v1/cart", 200, JSON),
            ("/api/v1/orders", 200, JSON),
            ("/admin", 401, HTML),
            ("/favicon.ico", 404, HTML),
            ("/nope", 404, HTML),
        ] {
            let r = ask(&get(path), &mut s);
            assert_eq!(r.status, status, "{path}");
            assert_eq!(r.content_type, Some(ct), "{path}");
        }
    }

    #[test]
    fn flaw_1_export_prints_its_trace() {
        let r = ask(
            &get("/api/v1/export?fmt=csv&from=2026-01-01"),
            &mut ShopState::new(),
        );
        assert_eq!(r.status, 500);
        assert_eq!(r.content_type, Some("text/plain; charset=utf-8"));
        let t = text(&r);
        assert!(t.starts_with("Traceback (most recent call last):"));
        assert!(t.contains("File \"shopd/export.py\", line 88, in render_csv"));
        assert!(t.contains("ValueError: unsupported range"));
    }

    #[test]
    fn flaw_2_cart_takes_negative_amounts() {
        let mut s = ShopState::new();
        let cast = |qty: &str, s: &mut ShopState| {
            ask(
                &with_body(
                    "POST",
                    "/api/v1/cart",
                    "Content-Type: application/json\r\n",
                    &format!("{{\"sku\":\"A-1001\",\"qty\":{qty},\"coupon\":\"WELCOME10\"}}"),
                ),
                s,
            )
        };
        let r = cast("3", &mut s);
        assert_eq!(
            (r.status, text(&r).as_str()),
            (201, "{\"ok\": true, \"items\": 3}")
        );
        let r = cast("-3", &mut s);
        assert_eq!(
            (r.status, text(&r).as_str()),
            (201, "{\"ok\": true, \"items\": -3}")
        );
        // Stateless: the same attempt answers the same.
        assert_eq!(cast("-3", &mut s), r);
        for bad in ["0", "\"3\"", "3.5", "null", "99999999999999999999"] {
            assert_eq!(cast(bad, &mut s).status, 400, "{bad}");
        }
        let r = ask(&with_body("POST", "/api/v1/cart", "", "{not json"), &mut s);
        assert_eq!(r.status, 400);
    }

    #[test]
    fn flaw_3_search_reflects_q_unescaped_and_capped() {
        let mut s = ShopState::new();
        let r = ask(
            &get("/search?q=hexeR3Fl3ct0rZ9%3C%3E%22%27&sort=name"),
            &mut s,
        );
        assert_eq!(r.status, 200);
        assert!(text(&r).contains("<p>Results for hexeR3Fl3ct0rZ9<>\"'</p>"));
        let long = "a".repeat(1000);
        let r = ask(&get(&format!("/search?q={long}")), &mut s);
        let t = text(&r);
        assert!(t.contains(&format!("Results for {}</p>", "a".repeat(MAX_REFLECTED))));
        assert!(!t.contains(&"a".repeat(MAX_REFLECTED + 1)));
        // Non-UTF-8 input is reflected as bytes, never a panic.
        let r = ask(&get("/search?q=%FF%FE%00x"), &mut s);
        assert!(r.body.windows(4).any(|w| w == b"\xff\xfe\0x"));
        // sort/page are validated, not reflected.
        let r = ask(&get("/search?q=shoes&sort=%3Cb%3E&page=%3Ci%3E"), &mut s);
        assert!(!text(&r).contains("<b>") && !text(&r).contains("<i>"));
        let r = ask(&get("/search?q=shoes&sort=name&page=2"), &mut s);
        assert!(text(&r).contains("3 found · page 2"));
    }

    #[test]
    fn flaw_4_other_users_are_readable() {
        let mut s = ShopState::new();
        let r = ask(&get("/api/v1/users/43"), &mut s);
        assert_eq!(r.status, 200);
        assert!(text(&r).contains("\"account\":\"acme-43\""));
        assert!(FOREIGN_ACCOUNT_MARKERS.iter().any(|m| text(&r).contains(m)));
        let own = ask(&get("/api/v1/users/42"), &mut s);
        assert_eq!(own.status, 200);
        assert!(!FOREIGN_ACCOUNT_MARKERS
            .iter()
            .any(|m| text(&own).contains(m)));
        assert_eq!(ask(&get("/api/v1/users/1"), &mut s).status, 403);
        assert_eq!(ask(&get("/api/v1/users/9001"), &mut s).status, 404);
        assert_eq!(ask(&get("/api/v1/users/x%00"), &mut s).status, 404);
        assert_eq!(
            ask(&get("/api/v1/users/99999999999999999999"), &mut s).status,
            404
        );
    }

    #[test]
    fn user_writes_are_checked_and_deletes_never_delete() {
        let mut s = ShopState::new();
        let r = ask(
            &with_body(
                "PUT",
                "/api/v1/users/42",
                "",
                r#"{"name":"Ada \"A\" Demo"}"#,
            ),
            &mut s,
        );
        assert_eq!(r.status, 200);
        assert!(text(&r).contains(r#""name":"Ada \"A\" Demo""#));
        let r = ask(
            &with_body("PUT", "/api/v1/users/43", "", r#"{"name":"x"}"#),
            &mut s,
        );
        assert_eq!(r.status, 403);
        let r = ask(&with_body("DELETE", "/api/v1/users/42", "", ""), &mut s);
        assert_eq!(r.status, 200);
        assert!(text(&r).contains("\"deleted\": false"));
    }

    #[test]
    fn login_sets_a_session_and_account_needs_it() {
        let mut s = ShopState::new();
        assert_eq!(ask(&get("/account"), &mut s).status, 302);
        let r = ask(
            &with_body("POST", "/login", "", "user=ada&pass=demo"),
            &mut s,
        );
        assert_eq!(r.status, 302);
        assert_eq!(header(&r, "location"), ["/account"]);
        let cookies = header(&r, "set-cookie");
        assert_eq!(
            cookies[0],
            "sid=demo-0001; Path=/; HttpOnly; SameSite=Strict"
        );
        assert!(cookies[1].starts_with(&format!("prefs={PREFS_COOKIE}")));
        let wrong = ask(&with_body("POST", "/login", "", "user=ada&pass=x"), &mut s);
        assert_eq!(wrong.status, 200);
        let acct = HttpMessage::request(
            format!(
                "GET /account HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\nCookie: sid=demo-0001\r\n\r\n"
            )
            .into_bytes(),
        );
        let r = ask(&acct, &mut s);
        assert_eq!(r.status, 200);
        assert!(text(&r).contains("Ada Demo"));
        s.reset();
        assert_eq!(ask(&acct, &mut s).status, 302);
    }

    #[test]
    fn profile_token_must_be_carried_and_is_one_time() {
        let mut s = ShopState::new();
        ask(
            &with_body("POST", "/login", "", "user=ada&pass=demo"),
            &mut s,
        );
        let cookie = "Cookie: sid=demo-0001\r\n";
        let form = HttpMessage::request(
            format!("GET /account/profile HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\n{cookie}\r\n")
                .into_bytes(),
        );
        let r = ask(&form, &mut s);
        assert!(text(&r).contains("value=\"t-0001-0001\""));
        let save = |tok: &str, s: &mut ShopState| {
            ask(
                &with_body(
                    "POST",
                    "/account/profile",
                    cookie,
                    &format!("csrf={tok}&display_name=Ada"),
                ),
                s,
            )
            .status
        };
        assert_eq!(save("t-9999-0001", &mut s), 403);
        assert_eq!(save("t-0001-0001", &mut s), 200);
        assert_eq!(save("t-0001-0001", &mut s), 403, "a token is used once");
        let r = ask(&form, &mut s);
        assert!(text(&r).contains("value=\"t-0002-0001\""));
    }

    #[test]
    fn host_must_be_the_shop() {
        let mut s = ShopState::new();
        let evil = HttpMessage::request(b"GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n".to_vec());
        assert_eq!(ask(&evil, &mut s).status, 421);
        let other_port =
            HttpMessage::request(b"GET / HTTP/1.1\r\nHost: 127.0.0.1:1\r\n\r\n".to_vec());
        assert_eq!(ask(&other_port, &mut s).status, 421);
        let two = HttpMessage::request(
            format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\nHost: 127.0.0.1:{PORT}\r\n\r\n")
                .into_bytes(),
        );
        assert_eq!(ask(&two, &mut s).status, 400);
        let none = HttpMessage::request(b"GET / HTTP/1.1\r\n\r\n".to_vec());
        assert_eq!(ask(&none, &mut s).status, 400);
        let abs = HttpMessage::request(
            format!("GET http://127.0.0.1:{PORT}/admin HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\n\r\n")
                .into_bytes(),
        );
        assert_eq!(ask(&abs, &mut s).status, 401);
        let abs_evil = HttpMessage::request(
            format!("GET http://evil.example/ HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\n\r\n")
                .into_bytes(),
        );
        assert_eq!(ask(&abs_evil, &mut s).status, 421);
    }

    /// QA: the `Host` check is exact — no other spelling of loopback, no
    /// missing port, no IPv6 literal, no userinfo or other-scheme trick.
    #[test]
    fn host_spellings_other_than_the_shop_are_misdirected() {
        let mut s = ShopState::new();
        for host in [
            "localhost:9000",
            "LOCALHOST:9000",
            "127.0.0.1",
            "127.0.0.1:09000",
            "127.0.0.1.:9000",
            "127.1:9000",
            "[::1]:9000",
            "[::ffff:127.0.0.1]:9000",
            "127.0.0.1:9000.evil.example",
            "evil.example:9000",
        ] {
            let m = HttpMessage::request(
                format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n").into_bytes(),
            );
            assert_eq!(ask(&m, &mut s).status, 421, "{host}");
        }
        for target in [
            "http://127.0.0.1:9000@evil.example/",
            "http://evil.example/?127.0.0.1:9000",
            "HTTP://localhost:9000/",
        ] {
            let m = HttpMessage::request(
                format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\n\r\n").into_bytes(),
            );
            assert_eq!(ask(&m, &mut s).status, 421, "{target}");
        }
    }

    /// QA: whatever `q` holds stays in the body — CR/LF cannot reach the
    /// head, and every response (incl. the reflection, 404, 421, 500) keeps
    /// one Content-Type, nosniff and the CSP.
    #[test]
    fn reflected_input_never_reaches_the_head() {
        let mut s = ShopState::new();
        for path in [
            "/search?q=a%0d%0aSet-Cookie:%20x=1%0d%0a%0d%0a<script>",
            "/nope%0d%0aX-Evil:%201",
            "/api/v1/export",
        ] {
            let r = ask(&get(path), &mut s);
            let wire = r.to_bytes(FIXED, false, false);
            let end = wire.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            let head = String::from_utf8_lossy(&wire[..end]).into_owned();
            assert!(
                !head.contains("Set-Cookie") && !head.contains("X-Evil"),
                "{head}"
            );
            assert_eq!(head.matches("Content-Type: ").count(), 1, "{head}");
            assert!(head.contains("X-Content-Type-Options: nosniff"));
            assert!(head.contains(&format!("Content-Security-Policy: {CSP}")));
        }
        let evil = HttpMessage::request(b"GET / HTTP/1.1\r\nHost: evil\r\n\r\n".to_vec());
        let r = ask(&evil, &mut s);
        assert_eq!(r.status, 421);
        assert!(r.content_type.is_some());
        assert!(Response::internal_error().content_type.is_some());
    }

    /// QA-1704: the 302 answers (the sign-in wall, a sign-in) carry one
    /// Content-Type like every other answer, with an empty body.
    #[test]
    fn redirects_carry_a_content_type() {
        let mut s = ShopState::new();
        let wall = ask(&get("/account"), &mut s);
        let signed = ask(
            &with_body("POST", "/login", "", "user=ada&pass=demo"),
            &mut s,
        );
        for r in [wall, signed] {
            assert_eq!(r.status, 302);
            assert!(r.body.is_empty());
            let wire = r.to_bytes(FIXED, false, false);
            let end = wire.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            let head = String::from_utf8_lossy(&wire[..end]).into_owned();
            assert_eq!(head.matches("Content-Type: ").count(), 1, "{head}");
            assert!(head.contains("Content-Length: 0"), "{head}");
        }
    }

    const FIXED: &str = "Wed, 18 Nov 2026 13:46:10 GMT";

    #[test]
    fn every_response_is_hardened() {
        let r = ask(&get("/"), &mut ShopState::new());
        let bytes = String::from_utf8(r.to_bytes("D", false, true)).unwrap();
        assert!(bytes.starts_with("HTTP/1.1 200 OK\r\nServer: shopd/2.4\r\nDate: D\r\n"));
        assert!(bytes.contains(&format!("Content-Security-Policy: {CSP}\r\n")));
        // QA: the directives `default-src` does not cover are named too.
        for d in [
            "base-uri 'none'",
            "form-action 'self'",
            "frame-ancestors 'none'",
        ] {
            assert!(CSP.contains(d), "{d}");
        }
        assert!(bytes.contains("X-Content-Type-Options: nosniff\r\n"));
        assert!(bytes.contains("Connection: close\r\n"));
        let head = r.to_bytes("D\r\nX-Evil: 1", true, false);
        let head = String::from_utf8(head).unwrap();
        assert!(head.ends_with("\r\n\r\n"));
        assert!(!head.contains("\r\nX-Evil"));
    }

    #[test]
    fn methods_are_checked() {
        let mut s = ShopState::new();
        let r = ask(&with_body("POST", "/", "", ""), &mut s);
        assert_eq!(r.status, 405);
        assert_eq!(header(&r, "allow"), ["GET, HEAD"]);
        let head = HttpMessage::request(
            format!("HEAD /admin HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\n\r\n").into_bytes(),
        );
        assert_eq!(ask(&head, &mut s).status, 401);
    }

    #[test]
    fn hostile_requests_never_panic() {
        let mut s = ShopState::new();
        for raw in [
            &b""[..],
            b"\r\n\r\n",
            b"GET",
            b"GET \xff\xfe HTTP/1.1\r\nHost: 127.0.0.1:9000\r\n\r\n",
            b"GET /api/v1/users/\xff HTTP/1.1\r\nHost: 127.0.0.1:9000\r\n\r\n",
            b"GET /search?q=%%%%%2 HTTP/1.1\r\nHost: 127.0.0.1:9000\r\n\r\n",
            b"GET /search?=&&&q HTTP/1.1\r\nHost: 127.0.0.1:9000\r\n\r\n",
            b"GET http:// HTTP/1.1\r\nHost: 127.0.0.1:9000\r\n\r\n",
            b"GET /account HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nCookie: ;;=;sid\r\n\r\n",
            b"POST /api/v1/cart HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
        ] {
            let _ = ask(&HttpMessage::request(raw.to_vec()), &mut s);
        }
    }

    #[test]
    fn many_logins_stay_bounded() {
        let mut s = ShopState::new();
        for _ in 0..(MAX_SESSIONS * 3) {
            ask(
                &with_body("POST", "/login", "", "user=ada&pass=demo"),
                &mut s,
            );
        }
        assert_eq!(s.sessions.len(), MAX_SESSIONS);
    }
}
