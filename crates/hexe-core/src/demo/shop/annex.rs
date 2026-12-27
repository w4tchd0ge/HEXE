//! The shop's second wing: routes only the full example project's session
//! visits (`docs/design/tour-demo.md` §15). The tutorial's twenty requests
//! never come here, so its rows and findings stay as the script says.
//!
//! Every flaw is planted, answers from fixed text in memory and touches
//! neither a file nor the network:
//!
//! | # | Route | Flaw | Found by |
//! |---|---|---|---|
//! | 5 | `GET /api/v2/stock?supplier=` | a quote breaks the made-up query | `error-dialect-sql` |
//! | 6 | `GET /go?next=` | redirects to any `.example` / `.test` host | `open-redirect` |
//! | 7 | `GET /download?file=` | `../` reaches a made-up `passwd` | by hand, or `path-traversal` with a payload list (the built-in is a template) |
//! | 8 | `GET /.git/HEAD`, `/.git/config` | repository metadata | `vcs-metadata-exposed` |
//! | 9 | `GET /static/app.js.bak` | an old copy of the script | `backup-file-probe` |
//! | 10 | `GET /crossdomain.xml` | allows every domain | `crossdomain-policy-probe` |
//! | 11 | `OPTIONS /legacy/` | advertises `PUT`, `DELETE`, `TRACE` | `http-methods-probe`, `broad-allow` |
//! | 12 | `GET /static/` | a directory listing | `directory-listing` |
//! | 13 | `GET /api/v2/config` | a made-up payments key | `secret-in-response` |
//! | 14 | `GET /api/v2/me` | reflects `Origin` with credentials | `cors-reflected-origin` |
//! | 15 | `GET /reset?token=` | a token in the address | `jwt-in-query`, `credentials-in-url` |
//! | 16 | `GET /legacy/login?password=` | a password in the address | `password-in-get` |
//! | 17 | `GET /newsletter` | a form without a token | `form-without-csrf-token` |
//! | 18 | `GET /static/shop.js` | names its source map | `source-map-reference` |
//! | 19 | `GET /api/openapi.json` | the API description | `api-description-exposed` |

use serde_json::{json, Value};

use super::{
    cap, escape, form_value, json_error, layout, not_allowed, only_get, price, signed_in, Req,
    Response, ShopState, APP_JS, HTML, JSON, OWN_USER, PRODUCTS, REDIRECT_TYPE,
};

/// Products `GET /api/v2/catalogue` lists: the session's one large answer.
const CATALOGUE: usize = 1_200;

/// The made-up account file flaw 7 serves for a path that leaves the
/// download folder. No file is read.
const PASSWD: &str =
    "root:x:0:0:root:/root:/bin/sh\ndaemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin\n\
shopd:x:990:990:Acme demo shop (made up):/srv/shopd:/usr/sbin/nologin\n";

const OPENAPI: &str = r##"{"openapi":"3.0.3","info":{"title":"Acme demo shop API","version":"2.4"},"paths":{"/api/v2/catalogue":{"get":{"summary":"Every product"}},"/api/v2/config":{"get":{"summary":"Client settings"}},"/api/v2/me":{"get":{"summary":"The signed-in customer"}},"/api/v2/reviews":{"get":{"summary":"Reviews"},"post":{"summary":"Write a review"}},"/api/v2/stock":{"get":{"summary":"Stock by supplier"}},"/api/v2/uploads":{"post":{"summary":"Send a picture"}},"/api/v2/orders/{id}":{"get":{"summary":"One order"},"patch":{"summary":"Change its note"}}}}"##;

const SHOP_JS: &str =
    "// Acme demo shop, bundled\n(function(){var c=document.querySelector('#cart');\
if(c){c.dataset.ready='1'}})();\n//# sourceMappingURL=shop.js.map\n";

const LISTING: &str = "<!doctype html><html><head><title>Index of /static/</title></head><body>\
<h1>Index of /static/</h1><pre><a href=\"../\">../</a>\n<a href=\"app.js\">app.js</a>\n\
<a href=\"app.js.bak\">app.js.bak</a>\n<a href=\"shop.js\">shop.js</a>\n\
<a href=\"site.css\">site.css</a>\n</pre></body></html>";

/// A 1×1 transparent PNG.
const PIXEL: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, b'I', b'H', b'D', b'R', 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, b'I', b'D', b'A', b'T',
    0x78, 0x9c, 0x63, 0, 1, 0, 0, 5, 0, 1, 0x0d, 0x0a, 0x2d, 0xb4, 0, 0, 0, 0, b'I', b'E', b'N',
    b'D', 0xae, 0x42, 0x60, 0x82,
];

/// Answers a route of this wing; `None` for any other path.
pub(super) fn route(req: &Req<'_>, state: &mut ShopState) -> Option<Response> {
    let m = req.method;
    Some(match req.path {
        b"/robots.txt" => only_get(m, || {
            Response::new(
                200,
                "text/plain; charset=utf-8",
                "User-agent: *\nDisallow: /admin\nDisallow: /legacy/\nDisallow: /backup\n",
            )
        }),
        b"/shop" => only_get(m, || moved("/products")),
        b"/static/shop.js" => only_get(m, || {
            Response::new(200, "text/javascript", SHOP_JS).with("Cache-Control", "max-age=3600")
        }),
        b"/static/app.js.bak" => only_get(m, || {
            let old = format!("// before the 2.4 rewrite, remove me\n{APP_JS}");
            Response::new(200, "application/octet-stream", old)
        }),
        b"/static/" => only_get(m, || Response::new(200, HTML, LISTING)),
        b"/static/logo.png" => only_get(m, || {
            Response::new(200, "image/png", PIXEL).with("ETag", "\"logo-24\"")
        }),
        b"/static/logo.svg" => only_get(m, || {
            Response::new(
                200,
                "image/svg+xml",
                "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 8 8\"><path d=\"M0 8 4 0l4 8z\"/></svg>",
            )
        }),
        b"/.git/HEAD" => only_get(m, || {
            Response::new(200, "text/plain; charset=utf-8", "ref: refs/heads/main\n")
        }),
        b"/.git/config" => only_get(m, || {
            Response::new(
                200,
                "text/plain; charset=utf-8",
                "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\
[remote \"origin\"]\n\turl = https://git.acme.example/shop.git\n",
            )
        }),
        b"/crossdomain.xml" => only_get(m, || {
            Response::new(
                200,
                "application/xml",
                "<?xml version=\"1.0\"?>\n<cross-domain-policy>\n  \
<allow-access-from domain=\"*\"/>\n</cross-domain-policy>\n",
            )
        }),
        b"/sitemap.xml" => only_get(m, sitemap),
        b"/legacy/" => match m {
            b"GET" => Response::page(200, "Old shop", "The old shop is closed."),
            b"OPTIONS" => Response {
                status: 200,
                content_type: Some(REDIRECT_TYPE),
                headers: Vec::new(),
                body: Vec::new(),
            }
            .with("Allow", "GET, HEAD, OPTIONS, PUT, DELETE, TRACE"),
            _ => not_allowed("GET, HEAD, OPTIONS"),
        },
        b"/legacy/login" => only_get(m, || {
            Response::page(410, "Gone", "Sign in on the new page.")
        }),
        b"/go" => only_get(m, || go(req)),
        b"/download" => only_get(m, || download(req)),
        b"/reset" => only_get(m, || {
            if req.param("token").is_some_and(|t| !t.is_empty()) {
                Response::page(200, "New password", "Choose a new password.")
            } else {
                Response::page(400, "Bad link", "This link is not complete.")
            }
        }),
        b"/newsletter" => match m {
            b"GET" => Response::new(
                200,
                HTML,
                layout(
                    "Newsletter",
                    "<form action=\"/newsletter\" method=\"post\"><input name=\"email\">\
<input name=\"name\"><button>Subscribe</button></form>",
                ),
            ),
            b"POST" => newsletter(req),
            _ => not_allowed("GET, HEAD, POST"),
        },
        b"/api/openapi.json" => only_get(m, || Response::new(200, JSON, OPENAPI)),
        b"/api/v2/catalogue" => only_get(m, catalogue),
        b"/api/v2/config" => only_get(m, config),
        b"/api/v2/me" => only_get(m, || me(req, state)),
        b"/api/v2/stock" => only_get(m, || stock(req)),
        b"/api/v2/reviews" => match m {
            b"GET" => reviews(req),
            b"POST" => review(req),
            _ => not_allowed("GET, HEAD, POST"),
        },
        b"/api/v2/uploads" => match m {
            b"POST" => upload(req),
            _ => not_allowed("POST"),
        },
        b"/api/v2/health" => only_get(m, || {
            json_error(503, "the search index is being rebuilt").with("Retry-After", "30")
        }),
        // The server answers the upgrade itself; anything else is told how.
        super::SUPPORT_SOCKET => only_get(m, || {
            Response::page(426, "Upgrade required", "This address speaks WebSocket.")
                .with("Upgrade", "websocket")
        }),
        p => {
            let id = p.strip_prefix(b"/api/v2/orders/")?;
            order(m, id, req)
        }
    })
}

fn moved(to: &str) -> Response {
    Response {
        status: 301,
        content_type: Some(REDIRECT_TYPE),
        headers: Vec::new(),
        body: Vec::new(),
    }
    .with("Location", to)
}

/// **Flaw 6.** Follows `next` to the shop's own pages and to any host under
/// the reserved `.example` and `.test`, so even a followed redirect
/// reaches nobody.
fn go(req: &Req<'_>) -> Response {
    let next = req.param("next").unwrap_or_default();
    let next = String::from_utf8_lossy(cap(&next, 200)).into_owned();
    let own = next.starts_with('/') && !next.starts_with("//") && !next.contains('\\');
    if !own && !reserved_host(&next) {
        return Response::page(400, "Bad address", "The shop does not link there.");
    }
    Response {
        status: 302,
        content_type: Some(REDIRECT_TYPE),
        headers: Vec::new(),
        body: Vec::new(),
    }
    .with("Location", next)
}

/// `http(s)://host/…` or `//host/…` with a plain host name under a
/// reserved top-level name (no port, no userinfo).
fn reserved_host(url: &str) -> bool {
    let rest = url
        .strip_prefix("https:")
        .or_else(|| url.strip_prefix("http:"))
        .unwrap_or(url);
    let Some(rest) = rest.strip_prefix("//") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    host.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        && (host.ends_with(".example") || host.ends_with(".test"))
}

/// **Flaw 7.** Three made-up downloads by name; a path that climbs out to
/// `etc/passwd` gets [`PASSWD`]. No file is ever opened.
fn download(req: &Req<'_>) -> Response {
    let file = req.param("file").unwrap_or_default();
    let file = String::from_utf8_lossy(cap(&file, 256)).into_owned();
    let text = |body: &str| Response::new(200, "text/plain; charset=utf-8", body);
    if file.contains("etc/passwd") && (file.contains("..") || file.starts_with('/')) {
        return text(PASSWD);
    }
    match file.as_str() {
        "size-guide.txt" => text("EU 36 = 23.0 cm\nEU 40 = 25.5 cm\nEU 44 = 28.0 cm\n"),
        "returns.txt" => text("Send it back within 30 days. (Made up, like the shop.)\n"),
        "price-list.csv" => {
            let mut out = String::from("sku,name,price\n");
            for p in PRODUCTS {
                out.push_str(&format!("{},{},{}\n", p.sku, p.name, price(p.cents)));
            }
            Response::new(200, "text/csv; charset=utf-8", out).with(
                "Content-Disposition",
                "attachment; filename=\"price-list.csv\"",
            )
        }
        _ => Response::page(404, "Not found", "There is no such download."),
    }
}

fn sitemap() -> Response {
    let mut out = String::from("<?xml version=\"1.0\"?>\n<urlset>\n");
    for p in PRODUCTS {
        out.push_str(&format!("  <url><loc>/products/{}</loc></url>\n", p.sku));
    }
    out.push_str("</urlset>\n");
    Response::new(200, "application/xml", out)
}

fn newsletter(req: &Req<'_>) -> Response {
    let body = req.body();
    let email = form_value(&body, "email").unwrap_or_default();
    let name = form_value(&body, "name").unwrap_or_default();
    if !email.contains(&b'@') {
        return Response::page(422, "Check the address", "That is not an e-mail address.");
    }
    let name = String::from_utf8_lossy(cap(&name, 64)).into_owned();
    Response::page(200, "Subscribed", &format!("Thank you, {name}."))
}

/// About 180 KiB of JSON: the large answer.
fn catalogue() -> Response {
    const COLOURS: [&str; 6] = ["black", "moss", "plum", "sand", "slate", "wine"];
    let items: Vec<Value> = (0..CATALOGUE)
        .map(|i| {
            let p = &PRODUCTS[i % PRODUCTS.len()];
            json!({
                "sku": format!("{}-{:04}", p.sku, i),
                "name": p.name,
                "category": p.cat,
                "colour": COLOURS[(i / PRODUCTS.len()) % COLOURS.len()],
                "size": 36 + i % 10,
                "price": price(p.cents),
                "stock": (i * 7) % 23,
            })
        })
        .collect();
    Response::new(
        200,
        JSON,
        json!({ "count": items.len(), "items": items }).to_string(),
    )
    .with("Cache-Control", "public, max-age=300")
}

/// **Flaw 13.** The key is made up here, from parts, so that no file of
/// the repository holds a string that reads like a live one.
fn config() -> Response {
    let key = format!("{}_{}_{}", "sk", "live", "4cmeDem0Sh0pN0tReal7391");
    let body = json!({
        "currency": "EUR",
        "features": { "reviews": true, "chat": true },
        "payments": { "provider": "pay.acme.example", "key": key },
        "note": "made up by HEXE for its example project",
    });
    Response::new(200, JSON, body.to_string())
}

/// **Flaw 14.** Any `Origin` is allowed, with credentials.
fn me(req: &Req<'_>, state: &mut ShopState) -> Response {
    let origin = req
        .msg
        .headers_named("origin")
        .next()
        .map(|h| String::from_utf8_lossy(cap(req.msg.span_bytes(h.value), 200)).into_owned());
    let mut r = if signed_in(req, state).is_some() {
        Response::new(
            200,
            JSON,
            json!({ "id": OWN_USER, "name": "Ada Demo", "newsletter": false }).to_string(),
        )
    } else {
        json_error(401, "sign in first")
    };
    if let Some(o) = origin {
        r = r
            .with("Access-Control-Allow-Origin", o)
            .with("Access-Control-Allow-Credentials", "true")
            .with("Vary", "Origin");
    }
    r
}

/// **Flaw 5.** No database: a quote or a trailing backslash gets the error
/// text a broken query would.
fn stock(req: &Req<'_>) -> Response {
    let s = req.param("supplier").unwrap_or_default();
    if s.iter().any(|b| matches!(b, b'\'' | b'"')) || s.ends_with(b"\\") {
        let body = json!({
            "ok": false,
            "error": "SQLite error: unrecognized token in: SELECT sku, qty FROM stock WHERE supplier = ?",
        });
        return Response::new(500, JSON, body.to_string());
    }
    let s = String::from_utf8_lossy(cap(&s, 64)).into_owned();
    let rows: Vec<Value> = PRODUCTS
        .iter()
        .enumerate()
        .filter(|(i, _)| s.is_empty() || (s == "north") == (i % 2 == 0))
        .map(|(i, p)| json!({ "sku": p.sku, "qty": 3 + i * 4 }))
        .collect();
    Response::new(
        200,
        JSON,
        json!({ "supplier": s, "stock": rows }).to_string(),
    )
}

fn reviews(req: &Req<'_>) -> Response {
    let sku = req.param("sku").unwrap_or_default();
    let sku = String::from_utf8_lossy(cap(&sku, 16)).into_owned();
    if !PRODUCTS.iter().any(|p| p.sku == sku) {
        return json_error(404, "no such product");
    }
    let body = json!({ "sku": sku, "reviews": [
        { "by": "Grace Example", "stars": 5, "text": "Kept my feet dry." },
        { "by": "Alan Example", "stars": 3, "text": "Runs one size small." },
    ]});
    Response::new(200, JSON, body.to_string())
}

fn review(req: &Req<'_>) -> Response {
    let Ok(Value::Object(o)) = serde_json::from_slice::<Value>(&req.body()) else {
        return json_error(400, "send a JSON object");
    };
    let stars = o.get("stars").and_then(Value::as_i64).unwrap_or(0);
    if !(1..=5).contains(&stars) {
        return json_error(422, "stars go from 1 to 5");
    }
    let text = o.get("text").and_then(Value::as_str).unwrap_or("");
    let text: String = text.chars().take(200).collect();
    let body = json!({ "ok": true, "stars": stars, "text": text, "state": "waiting for approval" });
    Response::new(202, JSON, body.to_string())
}

fn upload(req: &Req<'_>) -> Response {
    let multipart = req
        .msg
        .headers_named("content-type")
        .next()
        .is_some_and(|h| {
            req.msg
                .span_bytes(h.value)
                .to_ascii_lowercase()
                .starts_with(b"multipart/form-data")
        });
    if !multipart {
        return json_error(415, "send multipart/form-data");
    }
    let n = req.body().len();
    Response::new(
        201,
        JSON,
        json!({ "ok": true, "bytes": n, "url": "/static/logo.png" }).to_string(),
    )
    .with("Location", "/static/logo.png")
}

fn order(method: &[u8], id: &[u8], req: &Req<'_>) -> Response {
    let id = String::from_utf8_lossy(cap(id, 16)).into_owned();
    let n = id
        .strip_prefix("ORD-")
        .and_then(|n| n.parse::<u32>().ok())
        .filter(|n| (7001..=7006).contains(n));
    let Some(n) = n else {
        return json_error(404, "no such order");
    };
    match method {
        b"GET" => {
            let p = &PRODUCTS[n as usize % PRODUCTS.len()];
            let body = json!({ "id": id, "user": OWN_USER,
                "lines": [{ "sku": p.sku, "qty": 1, "price": price(p.cents) }] });
            Response::new(200, JSON, body.to_string())
        }
        b"PATCH" => match serde_json::from_slice::<Value>(&req.body()) {
            Ok(v) => {
                let note = v.get("note").and_then(Value::as_str).unwrap_or("");
                let note: String = note.chars().take(120).collect();
                Response::new(
                    200,
                    JSON,
                    json!({ "id": id, "note": escape(&note) }).to_string(),
                )
            }
            Err(_) => json_error(400, "send a JSON object"),
        },
        b"DELETE" => json_error(409, "a delivered order cannot be cancelled"),
        _ => not_allowed("GET, HEAD, PATCH, DELETE"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_leave_only_for_reserved_names() {
        for ok in [
            "https://hexe-redirect-probe.example/",
            "//hexe-redirect-probe.example/",
            "http://a.test",
        ] {
            assert!(reserved_host(ok), "{ok}");
        }
        for bad in [
            "https://example.org/",
            "https://a.example@evil.org/",
            "https://evil.org/.example",
            "https://a.example:80/",
            "https:/a.example",
            "javascript:alert(1)//.example",
            "",
        ] {
            assert!(!reserved_host(bad), "{bad}");
        }
    }
}
