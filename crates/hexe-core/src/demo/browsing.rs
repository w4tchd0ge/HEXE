//! The recorded traffic of the full example project: a few hundred
//! requests to the demo shop after the twenty of [`super::session`]
//! (`docs/design/tour-demo.md` §15).
//!
//! [`visits`] is data from a seed: the same list on every run. It first
//! calls at every route and planted flaw once, then browses the way
//! customers and a phone app do. [`chat`] holds the support chat's
//! WebSocket conversation. Both are sent through HEXE's own proxy, so the
//! rows are real traffic.

use std::net::SocketAddr;
use std::time::Duration;

use base64::Engine as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::session::{RequestForm, USER_AGENT};
use super::shop::{PREFS_COOKIE, SUPPORT_SOCKET};
use crate::http::HttpMessage;
use crate::websocket::frame::{encode_frame, parse_header};
use crate::websocket::Opcode;

/// Requests [`visits`] makes.
pub const VISITS: usize = 280;

/// The canary the example project watches: planted in a search, a review
/// and the newsletter form.
pub const CANARY: &str = "cnry_ExampleShopDemo1";

/// The phone app's browser line.
const APP_AGENT: &str = "AcmeShopApp/3.2 (Android 15; example)";

const HTML: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
const FORM: &str = "application/x-www-form-urlencoded";
const JSON: &str = "application/json";
const BOUNDARY: &str = "----hexeExampleUpload";

/// One request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visit {
    /// Method.
    pub method: &'static str,
    /// Path and query.
    pub path: String,
    /// Further headers (a body's `Content-Type` among them).
    pub headers: Vec<(&'static str, String)>,
    /// The body.
    pub body: Vec<u8>,
    /// From the phone app rather than the browser.
    pub app: bool,
}

impl Visit {
    fn new(method: &'static str, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            headers: Vec::new(),
            body: Vec::new(),
            app: false,
        }
    }

    fn get(path: impl Into<String>) -> Self {
        Self::new("GET", path)
    }

    fn with(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    fn sending(self, kind: &str, body: impl Into<Vec<u8>>) -> Self {
        let mut v = self.with("Content-Type", kind);
        v.body = body.into();
        v
    }

    fn by_app(mut self) -> Self {
        self.app = true;
        self
    }

    /// The raw request for the shop at `shop`, signed in as `sid`.
    pub fn to_request(&self, shop: SocketAddr, form: RequestForm, sid: &str) -> HttpMessage {
        let target = match form {
            RequestForm::Origin => self.path.clone(),
            RequestForm::Absolute => format!("http://{shop}{}", self.path),
        };
        let agent = if self.app { APP_AGENT } else { USER_AGENT };
        let api = self.app || self.path.starts_with("/api/");
        let accept = if api { "*/*" } else { HTML };
        let mut raw = format!(
            "{} {target} HTTP/1.1\r\nHost: {shop}\r\nUser-Agent: {agent}\r\nAccept: {accept}\r\n",
            self.method
        );
        if form == RequestForm::Absolute {
            raw.push_str("Proxy-Connection: Keep-Alive\r\n");
        }
        raw.push_str(&format!("Cookie: sid={sid}; prefs={PREFS_COOKIE}\r\n"));
        for (n, v) in &self.headers {
            raw.push_str(&format!("{n}: {v}\r\n"));
        }
        if !self.body.is_empty() {
            raw.push_str(&format!("Content-Length: {}\r\n", self.body.len()));
        }
        raw.push_str("\r\n");
        let mut raw = raw.into_bytes();
        raw.extend_from_slice(&self.body);
        HttpMessage::request(raw)
    }
}

/// splitmix64: small, fixed and good enough to pick from lists.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n.max(1) as u64).unwrap_or(0)
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from.get(self.below(from.len())).copied().unwrap_or("")
    }
}

/// A token that reads as a JWT; its signature is the word `made-up`.
fn reset_token() -> String {
    let b64 = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s);
    format!(
        "{}.{}.{}",
        b64(r#"{"alg":"HS256","typ":"JWT"}"#),
        b64(r#"{"sub":"42","use":"reset","iat":1794821400,"exp":1794825000}"#),
        b64("made-up")
    )
}

fn upload(name: &str, note: &str) -> Visit {
    let body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\n{note}\r\n\
--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"picture\"; filename=\"{name}\"\r\n\
Content-Type: image/png\r\n\r\n\u{89}PNG made-up picture\r\n--{BOUNDARY}--\r\n"
    );
    Visit::new("POST", "/api/v2/uploads").sending(
        &format!("multipart/form-data; boundary={BOUNDARY}"),
        body.into_bytes(),
    )
}

/// Every route of the second wing, each planted flaw's ordinary request
/// among them.
fn tour() -> Vec<Visit> {
    let review = |stars: i64, text: &str| {
        let body = serde_json::json!({ "sku": "A-1003", "stars": stars, "text": text });
        Visit::new("POST", "/api/v2/reviews").sending(JSON, body.to_string())
    };
    vec![
        Visit::get("/robots.txt"),
        Visit::get("/sitemap.xml"),
        Visit::get("/shop"),
        Visit::get("/products"),
        Visit::get("/static/shop.js"),
        Visit::get("/static/logo.svg"),
        Visit::get("/static/logo.png"),
        Visit::get("/static/"),
        Visit::get("/api/openapi.json"),
        Visit::get("/api/v2/config"),
        Visit::get("/api/v2/catalogue"),
        Visit::get("/api/v2/stock?supplier=north"),
        Visit::get("/api/v2/me").with("Origin", "https://partner.example"),
        Visit::get("/api/v2/orders/ORD-7005"),
        Visit::new("PATCH", "/api/v2/orders/ORD-7006")
            .sending(JSON, r#"{"note":"leave it at the desk"}"#),
        Visit::new("DELETE", "/api/v2/orders/ORD-7001"),
        review(5, "Warm and dry."),
        review(9, "Eleven out of ten."),
        upload("boots.png", "after one winter"),
        Visit::new("POST", "/api/v2/uploads").sending(JSON, r#"{"picture":"none"}"#),
        Visit::get("/go?next=%2Fproducts"),
        Visit::get("/download?file=size-guide.txt"),
        Visit::get("/download?file=price-list.csv"),
        Visit::get("/newsletter"),
        Visit::new("POST", "/newsletter")
            .sending(FORM, "email=ada.demo%40example.com&name=Ada+Demo"),
        Visit::new("POST", "/newsletter").sending(FORM, "email=nobody&name=Ada"),
        Visit::get(format!("/reset?token={}", reset_token())),
        Visit::get("/legacy/login?user=ada&password=demo"),
        Visit::new("OPTIONS", "/legacy/"),
        // `demo:demo`
        Visit::get("/admin").with("Authorization", "Basic ZGVtbzpkZW1v"),
        Visit::get("/api/v2/health"),
        Visit::new("HEAD", "/products"),
        // The canary, planted in three places and read back in one more.
        Visit::get(format!("/search?q={CANARY}&sort=name")),
        Visit::get("/recent"),
        review(4, CANARY),
        Visit::new("POST", "/newsletter")
            .sending(FORM, format!("email=canary%40example.com&name={CANARY}")),
    ]
}

/// One page a customer or the app might ask for next.
fn browse(d: &mut Dice) -> Visit {
    const SKUS: [&str; 7] = [
        "A-1001", "A-1002", "A-1003", "B-2001", "B-2002", "C-3001", "D-4001",
    ];
    const WORDS: [&str; 8] = [
        "boots", "coat", "bag", "rain", "wool", "sneakers", "size+44", "gift",
    ];
    match d.below(20) {
        0..=2 => Visit::get(format!("/products/{}", d.pick(&SKUS))),
        3 | 4 => Visit::get(format!(
            "/products?cat={}",
            d.pick(&["shoes", "coats", "accessories"])
        )),
        5..=7 => Visit::get(format!(
            "/search?q={}&sort={}&page={}",
            d.pick(&WORDS),
            d.pick(&["name", "price"]),
            1 + d.below(3)
        )),
        8 => Visit::get("/"),
        9 => Visit::get(d.pick(&["/static/app.js", "/static/site.css", "/static/shop.js"])),
        10 => Visit::get("/api/v1/cart").by_app(),
        11 => {
            let body = serde_json::json!({ "sku": d.pick(&SKUS), "qty": 1 + d.below(4) });
            Visit::new("POST", "/api/v1/cart")
                .sending(JSON, body.to_string())
                .by_app()
        }
        12 => Visit::get("/api/v1/orders").by_app(),
        13 => Visit::get(format!("/api/v2/orders/ORD-70{:02}", d.below(9))).by_app(),
        14 | 15 => Visit::get(format!("/api/v2/reviews?sku={}", d.pick(&SKUS))).by_app(),
        16 => Visit::get(format!(
            "/api/v2/stock?supplier={}",
            d.pick(&["north", "south"])
        ))
        .by_app(),
        17 => Visit::get("/api/v2/me").by_app(),
        18 => Visit::get(d.pick(&["/recent", "/account", "/newsletter"])),
        _ => Visit::get(d.pick(&["/sale", "/products/A-9999", "/download?file=returns.txt"])),
    }
}

/// The [`VISITS`] requests, the same on every run.
pub fn visits() -> Vec<Visit> {
    let mut dice = Dice(0x4e58_4544_454d_4f32);
    let mut out = tour();
    while out.len() < VISITS {
        out.push(browse(&mut dice));
    }
    out
}

/// What the customer writes in the support chat.
pub const CHAT: [&str; 4] = [
    r#"{"type":"hello","customer":42}"#,
    r#"{"type":"message","text":"Where is order ORD-7005?"}"#,
    r#"{"type":"message","text":"Can I change the address?"}"#,
    r#"{"type":"bye"}"#,
];

/// How long the chat waits for the proxy or the shop.
const CHAT_WAIT: Duration = Duration::from_secs(3);

/// Holds the support chat with the shop at `shop` through the proxy at
/// `proxy` (both on loopback): one WebSocket connection, four messages each
/// way, closed properly.
pub async fn chat(proxy: SocketAddr, shop: SocketAddr, sid: &str) -> std::io::Result<()> {
    let refuse = |why: &str| std::io::Error::other(why.to_owned());
    if !proxy.ip().is_loopback() || !shop.ip().is_loopback() {
        return Err(refuse("not on this machine"));
    }
    let talk = async {
        let mut s = TcpStream::connect(proxy).await?;
        let path = String::from_utf8_lossy(SUPPORT_SOCKET);
        let head = format!(
            "GET http://{shop}{path} HTTP/1.1\r\nHost: {shop}\r\nUser-Agent: {USER_AGENT}\r\n\
Cookie: sid={sid}\r\nOrigin: http://{shop}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: aGV4ZS1leGFtcGxlLWtleQ==\r\n\r\n"
        );
        s.write_all(head.as_bytes()).await?;
        let mut buf = Vec::new();
        let end = loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
            read_more(&mut s, &mut buf).await?;
        };
        if !buf.starts_with(b"HTTP/1.1 101") {
            return Err(refuse("the shop did not open the chat"));
        }
        buf.drain(..end);
        for (i, text) in CHAT.iter().enumerate() {
            let mask = [0x48, 0x45, 0x58, u8::try_from(i).unwrap_or(0)];
            let frame = encode_frame(true, 0, Opcode::Text, Some(mask), text.as_bytes());
            s.write_all(&frame).await?;
            take_frame(&mut s, &mut buf).await?;
        }
        let bye = encode_frame(
            true,
            0,
            Opcode::Close,
            Some([1, 2, 3, 4]),
            &1000u16.to_be_bytes(),
        );
        s.write_all(&bye).await?;
        take_frame(&mut s, &mut buf).await
    };
    tokio::time::timeout(CHAT_WAIT, talk)
        .await
        .map_err(|_| refuse("the chat took too long"))?
}

async fn read_more(s: &mut TcpStream, buf: &mut Vec<u8>) -> std::io::Result<()> {
    let mut piece = [0u8; 2048];
    let n = s.read(&mut piece).await?;
    if n == 0 || buf.len() > 64 * 1024 {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    buf.extend_from_slice(piece.get(..n).unwrap_or_default());
    Ok(())
}

/// Reads one frame off the connection.
async fn take_frame(s: &mut TcpStream, buf: &mut Vec<u8>) -> std::io::Result<()> {
    loop {
        let head = parse_header(buf).map_err(|e| std::io::Error::other(e.to_string()))?;
        if let Some(h) = head {
            let whole = usize::try_from(h.len)
                .unwrap_or(usize::MAX)
                .saturating_add(h.header_len);
            if buf.len() >= whole {
                buf.drain(..whole);
                return Ok(());
            }
        }
        read_more(s, buf).await?;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::demo::shop::{respond, ShopState};
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn the_visits_are_the_same_every_time_and_varied() {
        let a = visits();
        assert_eq!(a, visits());
        assert_eq!(a.len(), VISITS);
        let shop: SocketAddr = "127.0.0.1:9000".parse().unwrap();
        let mut state = ShopState::new();
        let mut statuses: BTreeMap<u16, usize> = BTreeMap::new();
        let mut types = BTreeSet::new();
        let mut largest = 0;
        for v in &a {
            let r = respond(
                &v.to_request(shop, RequestForm::Origin, "demo-0001"),
                &mut state,
                9000,
            );
            *statuses.entry(r.status).or_default() += 1;
            types.extend(r.content_type.map(|t| t.split(';').next().unwrap_or(t)));
            largest = largest.max(r.body.len());
        }
        for s in [200, 201, 202, 301, 302, 401, 404, 409, 410, 415, 422, 503] {
            assert!(statuses.contains_key(&s), "no {s} in {statuses:?}");
        }
        let methods: BTreeSet<_> = a.iter().map(|v| v.method).collect();
        assert_eq!(methods.len(), 6, "{methods:?}");
        assert!(types.len() >= 9, "{types:?}");
        assert!((100_000..400_000).contains(&largest), "{largest}");
    }

    #[test]
    fn found_by_ffuf_paths_stay_unvisited() {
        for v in visits() {
            for p in [
                "/backup",
                "/legacy/export",
                "/static/uploads",
                "/api/v1/export.old",
            ] {
                assert!(!v.path.starts_with(p), "{}", v.path);
            }
        }
    }
}
