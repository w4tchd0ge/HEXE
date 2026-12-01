//! The scripted browsing session that seeds the example project.
//!
//! [`session_script`] lists the twenty requests of someone browsing the
//! shop, in the storyboards' order (`docs/design/lens-shell.md` mocks 1/3):
//! `#4 POST /login` is the only 3xx, `#11 POST /api/v1/cart` the cart lead,
//! `#12 GET /api/v1/export` the only 5xx, `#20 GET /search?q=shoes…` the
//! last row. It is data: the tutorial's seed renders each step with
//! [`SessionStep::to_request`] and sends it through HEXE's proxy, so the
//! rows are real proxy traffic. [`play_session`] sends it straight to a
//! shop (tests).

use std::net::SocketAddr;

use crate::http::HttpMessage;
use crate::net::{Client, Exchange, NetError, Scheme, SendOptions, Target};

use super::shop::PREFS_COOKIE;

/// The session id a fresh shop issues at the first login (`#4`).
pub const FIRST_SID: &str = "demo-0001";

/// The storyboards' browser.
pub const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) Firefox/131.0";

/// The `#11` cart body (Recast chapter: `3` becomes `-3`).
pub const CART_BODY: &str = r#"{"sku":"A-1001","qty":3,"coupon":"WELCOME10"}"#;

/// What a step asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accept {
    /// A page: the browser's HTML `Accept`.
    Page,
    /// A script, stylesheet or icon.
    Asset,
    /// An API call: `*/*`.
    Api,
}

/// How the request line names the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestForm {
    /// `GET /path HTTP/1.1`, as sent to the shop itself.
    Origin,
    /// `GET http://127.0.0.1:<port>/path HTTP/1.1` plus
    /// `Proxy-Connection: Keep-Alive`, as a browser sends it to a proxy.
    Absolute,
}

/// One request of the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionStep {
    /// Row id in a fresh project (`#1` … `#20`).
    pub id: u32,
    /// Method.
    pub method: &'static str,
    /// Origin-form target (path and query).
    pub path: &'static str,
    /// What the browser accepts.
    pub accept: Accept,
    /// Sends the session cookies (after the login).
    pub signed_in: bool,
    /// `Content-Type` and body, if any.
    pub body: Option<(&'static str, &'static str)>,
    /// The status the shop answers with.
    pub expect: u16,
}

impl SessionStep {
    /// The raw request for a shop at `shop`, carrying session id `sid` when
    /// [`SessionStep::signed_in`].
    pub fn to_request(&self, shop: SocketAddr, form: RequestForm, sid: &str) -> HttpMessage {
        let target = match form {
            RequestForm::Origin => self.path.to_owned(),
            RequestForm::Absolute => format!("http://{shop}{}", self.path),
        };
        let accept = match self.accept {
            Accept::Page => "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            Accept::Asset | Accept::Api => "*/*",
        };
        let mut raw = format!(
            "{} {target} HTTP/1.1\r\nHost: {shop}\r\nUser-Agent: {USER_AGENT}\r\nAccept: {accept}\r\n",
            self.method
        );
        if form == RequestForm::Absolute {
            raw.push_str("Proxy-Connection: Keep-Alive\r\n");
        }
        if self.signed_in {
            raw.push_str(&format!("Cookie: sid={sid}; prefs={PREFS_COOKIE}\r\n"));
        }
        match self.body {
            Some((ctype, body)) => raw.push_str(&format!(
                "Content-Type: {ctype}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )),
            None => raw.push_str("\r\n"),
        }
        HttpMessage::request(raw.into_bytes())
    }
}

const fn step(
    id: u32,
    method: &'static str,
    path: &'static str,
    accept: Accept,
    signed_in: bool,
    expect: u16,
) -> SessionStep {
    SessionStep {
        id,
        method,
        path,
        accept,
        signed_in,
        body: None,
        expect,
    }
}

const FORM: &str = "application/x-www-form-urlencoded";
const JSON: &str = "application/json";

const SCRIPT: [SessionStep; 20] = [
    step(1, "GET", "/", Accept::Page, false, 200),
    step(2, "GET", "/static/app.js", Accept::Asset, false, 200),
    step(3, "GET", "/static/site.css", Accept::Asset, false, 200),
    SessionStep {
        body: Some((FORM, "user=ada&pass=demo")),
        ..step(4, "POST", "/login", Accept::Page, false, 302)
    },
    step(5, "GET", "/account", Accept::Page, true, 200),
    step(
        6,
        "GET",
        "/search?q=hexe&sort=name&page=1",
        Accept::Page,
        true,
        200,
    ),
    step(7, "GET", "/api/v1/users/42", Accept::Api, true, 200),
    step(8, "GET", "/api/v1/users/1", Accept::Api, true, 403),
    step(9, "GET", "/api/v1/users/9001", Accept::Api, true, 404),
    step(10, "GET", "/api/v1/orders", Accept::Api, true, 200),
    SessionStep {
        body: Some((JSON, CART_BODY)),
        ..step(11, "POST", "/api/v1/cart", Accept::Api, true, 201)
    },
    step(
        12,
        "GET",
        "/api/v1/export?fmt=csv&from=2026-01-01",
        Accept::Api,
        true,
        500,
    ),
    step(13, "GET", "/admin", Accept::Page, true, 401),
    step(
        14,
        "GET",
        "/search?q=%3Cscript%3E&sort=price",
        Accept::Page,
        true,
        200,
    ),
    SessionStep {
        body: Some((JSON, r#"{"name":"Ada Demo"}"#)),
        ..step(15, "PUT", "/api/v1/users/42", Accept::Api, true, 200)
    },
    step(16, "DELETE", "/api/v1/users/42", Accept::Api, true, 200),
    step(17, "GET", "/favicon.ico", Accept::Asset, true, 404),
    step(18, "GET", "/api/v1/orders", Accept::Api, true, 200),
    step(19, "GET", "/account", Accept::Page, true, 200),
    step(
        20,
        "GET",
        "/search?q=shoes&sort=name&page=2",
        Accept::Page,
        true,
        200,
    ),
];

/// The twenty-request browsing session, in order.
pub fn session_script() -> &'static [SessionStep] {
    &SCRIPT
}

/// The `sid` a login response sets, if any.
pub fn session_id(response: &HttpMessage) -> Option<String> {
    response.headers_named("set-cookie").find_map(|h| {
        let v = response.span_bytes(h.value);
        let v = std::str::from_utf8(v).ok()?;
        let first = v.split(';').next()?.trim();
        first.strip_prefix("sid=").map(str::to_owned)
    })
}

/// Plays the session straight against the shop at `shop` (origin form),
/// one request at a time, carrying the session id the login sets as a
/// browser would. Returns every exchange in order.
pub async fn play_session(client: &Client, shop: SocketAddr) -> Result<Vec<Exchange>, NetError> {
    let target = Target::new(Scheme::Http, shop.ip().to_string(), shop.port());
    let mut sid = FIRST_SID.to_owned();
    let mut out = Vec::with_capacity(SCRIPT.len());
    for s in session_script() {
        let request = s.to_request(shop, RequestForm::Origin, &sid);
        let exchange = client
            .send(&target, &request, &SendOptions::default())
            .await?;
        if let Some(new) = session_id(&exchange.response) {
            sid = new;
        }
        out.push(exchange);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn the_script_matches_the_storyboards() {
        let s = session_script();
        assert_eq!(s.len(), 20);
        assert!(s.iter().enumerate().all(|(i, st)| st.id as usize == i + 1));
        assert_eq!(s.iter().filter(|st| st.expect >= 500).count(), 1);
        assert_eq!(
            s.iter()
                .filter(|st| (300..400).contains(&st.expect))
                .count(),
            1
        );
        let eleven = &s[10];
        assert_eq!((eleven.method, eleven.path), ("POST", "/api/v1/cart"));
        assert_eq!(eleven.body, Some((JSON, CART_BODY)));
        assert_eq!(s[15].method, "DELETE");
        assert_eq!(s[19].path, "/search?q=shoes&sort=name&page=2");
    }

    #[test]
    fn requests_render_in_both_forms() {
        let shop: SocketAddr = "127.0.0.1:9000".parse().unwrap();
        let s = &session_script()[10];
        let origin = s.to_request(shop, RequestForm::Origin, "demo-0001");
        let text = origin.to_text_lossy();
        assert!(text.starts_with("POST /api/v1/cart HTTP/1.1\r\nHost: 127.0.0.1:9000\r\n"));
        assert!(text.contains("Cookie: sid=demo-0001; prefs="));
        assert!(text.contains("Content-Length: 45\r\n"));
        assert!(text.ends_with(CART_BODY));
        assert!(!text.contains("Proxy-Connection"));
        let abs = s.to_request(shop, RequestForm::Absolute, "demo-0001");
        let text = abs.to_text_lossy();
        assert!(text.starts_with("POST http://127.0.0.1:9000/api/v1/cart HTTP/1.1\r\n"));
        assert!(text.contains("Proxy-Connection: Keep-Alive\r\n"));
    }
}
