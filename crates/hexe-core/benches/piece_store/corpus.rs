//! Inputs the tool makes itself: a seeded synthetic pentest session and
//! the example project's demo-shop session, written into temporary history
//! databases through the real `HistoryStore::insert`.
//!
//! # The synthetic session
//!
//! [`Synthetic`] imitates what a history holds after a day of testing one
//! application (no real traffic; every byte comes from a splitmix64
//! generator, so the same seed gives a byte-identical corpus):
//!
//! - four hosts (`shop`, `api`, `static`, `intranet` under `corp.test`);
//! - HTML pages sharing a layout of several KiB per site (head, navigation,
//!   footer) with per-response tokens in the middle of the body (request
//!   id, render time, CSRF token);
//! - JSON APIs: paginated lists (some large), single objects, a profile, a
//!   cart POST, each wrapped with a request id and a timestamp;
//! - static assets (CSS/JS of 20–200 KiB) fetched again and again with
//!   identical bodies but changing `Date`, `Age`, `X-Request-Id` and
//!   sometimes `Set-Cookie`, plus `304 Not Modified` answers;
//! - bodies compressed on the wire (`Content-Encoding: gzip` over
//!   high-entropy bytes) and binary bodies (PNG and WOFF2 magic numbers
//!   over high-entropy bytes), some repeated exactly;
//! - browser request heads (User-Agent, Accept*, a long `Cookie` with one
//!   rotating value);
//! - two Ritual-style bursts (near-identical requests differing in one
//!   value, near-identical responses reflecting it) and three scanner-style
//!   bursts with payload variants;
//! - form posts, redirects, error pages and rows without a response.
//!
//! `Sharing::Low` keeps the shape and repeats far less (most assets,
//! binaries and layouts are met one to three times; shorter bursts).
//!
//! Burst payloads are benign markers and shapes (`user0042`,
//! `hxprobe17'`), never working attack strings.

use std::net::SocketAddr;
use std::path::Path;
use std::time::{Duration, SystemTime};

use hexe_core::demo::{play_session, DemoShop, ShopConfig};
use hexe_core::history::{HistoryOutcome, HistoryStore, NewEntry, StoreOptions, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Client, ClientConfig, ConnectPolicy, Scheme, Target};

use super::Res;

/// The default seed of the synthetic session.
pub const DEFAULT_SEED: u64 = 0x5eed_2026_1206;
/// Exchanges of the synthetic session at scale 1.
pub const DEFAULT_EXCHANGES: usize = 5000;
/// A token planted in very few messages (the "rare" needle).
pub const RARE_MARKER: &str = "quartz-heron-marker";
/// Rows inserted per transaction (the recorder's batch size).
const BATCH: usize = 256;
/// 2026-01-01 00:00:00 UTC: when the synthetic session starts.
const SESSION_START: u64 = 1_767_225_600;

const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const ACCEPT_PAGE: &str =
    "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8";
const ACCEPT_JSON: &str = "application/json, text/plain, */*";
const ACCEPT_ANY: &str = "*/*";
/// Response headers every answer of the application carries.
const SECURITY: &str = "Strict-Transport-Security: max-age=63072000; includeSubDomains; preload\r\n\
X-Content-Type-Options: nosniff\r\n\
X-Frame-Options: SAMEORIGIN\r\n\
Referrer-Policy: strict-origin-when-cross-origin\r\n\
Content-Security-Policy: default-src 'self'; script-src 'self' https://static.corp.test; \
style-src 'self' https://static.corp.test 'unsafe-inline'; img-src 'self' data: https://static.corp.test; \
font-src https://static.corp.test; connect-src 'self' https://api.corp.test; frame-ancestors 'self'\r\n";

/// Words the generated text is made of.
const WORDS: &[&str] = &[
    "account",
    "address",
    "amber",
    "archive",
    "basket",
    "billing",
    "border",
    "branch",
    "bundle",
    "button",
    "canvas",
    "catalog",
    "central",
    "channel",
    "checkout",
    "classic",
    "cluster",
    "collection",
    "compact",
    "contact",
    "content",
    "control",
    "copper",
    "counter",
    "courier",
    "custom",
    "default",
    "delivery",
    "detail",
    "digital",
    "display",
    "document",
    "edition",
    "element",
    "express",
    "feature",
    "filter",
    "footer",
    "gallery",
    "garden",
    "general",
    "harbor",
    "header",
    "history",
    "holiday",
    "invoice",
    "island",
    "journal",
    "kitchen",
    "lantern",
    "ledger",
    "library",
    "limited",
    "linen",
    "listing",
    "marble",
    "margin",
    "market",
    "member",
    "message",
    "method",
    "mirror",
    "module",
    "native",
    "network",
    "notice",
    "number",
    "office",
    "option",
    "orchard",
    "order",
    "outline",
    "package",
    "panel",
    "partner",
    "payment",
    "pattern",
    "picture",
    "pocket",
    "premium",
    "preview",
    "pricing",
    "primary",
    "printed",
    "product",
    "profile",
    "project",
    "quality",
    "quarter",
    "receipt",
    "record",
    "region",
    "release",
    "report",
    "request",
    "review",
    "ribbon",
    "sample",
    "season",
    "section",
    "select",
    "service",
    "session",
    "setting",
    "shipping",
    "silver",
    "single",
    "social",
    "source",
    "special",
    "standard",
    "station",
    "status",
    "storage",
    "student",
    "studio",
    "subject",
    "summary",
    "support",
    "surface",
    "system",
    "table",
    "ticket",
    "timber",
    "total",
    "tracking",
    "update",
    "validate",
    "value",
    "vendor",
    "version",
    "village",
    "voucher",
    "wallet",
    "window",
    "winter",
    "wooden",
    "workshop",
];

/// A splitmix64 generator: deterministic bytes without a `rand` dependency.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    /// A generator seeded with `seed`.
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next 64 pseudo-random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `n` (0 for `n == 0`).
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            0
        } else {
            self.next_u64() % n
        }
    }

    /// A number in `lo..=hi`.
    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.below(hi.saturating_sub(lo) + 1)
    }

    /// True in `pct` percent of the calls.
    fn chance(&mut self, pct: u64) -> bool {
        self.below(100) < pct
    }

    /// `digits` lowercase hex digits.
    fn hex(&mut self, digits: usize) -> String {
        let mut out = String::with_capacity(digits + 16);
        while out.len() < digits {
            out.push_str(&format!("{:016x}", self.next_u64()));
        }
        out.truncate(digits);
        out
    }

    /// Appends `n` high-entropy bytes.
    fn noise(&mut self, out: &mut Vec<u8>, n: usize) {
        let end = out.len() + n;
        while out.len() < end {
            out.extend_from_slice(&self.next_u64().to_le_bytes());
        }
        out.truncate(end);
    }

    /// A word of the vocabulary.
    fn word(&mut self) -> &'static str {
        let i = self.below(WORDS.len() as u64) as usize;
        WORDS.get(i).copied().unwrap_or("word")
    }

    /// Between `lo` and `hi` words joined by `sep`.
    fn words_between(&mut self, lo: u64, hi: u64, sep: &str) -> String {
        let n = self.range(lo, hi) as usize;
        self.words(n, sep)
    }

    /// `n` words joined by `sep`.
    fn words(&mut self, n: usize, sep: &str) -> String {
        let mut out = String::new();
        for i in 0..n {
            if i > 0 {
                out.push_str(sep);
            }
            out.push_str(self.word());
        }
        out
    }
}

/// A host of the synthetic application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Host {
    name: &'static str,
    port: u16,
    https: bool,
}

impl Host {
    /// The `Host` header value.
    fn authority(&self) -> String {
        match (self.https, self.port) {
            (true, 443) | (false, 80) => self.name.to_owned(),
            _ => format!("{}:{}", self.name, self.port),
        }
    }

    /// `scheme://authority`.
    fn origin(&self) -> String {
        let scheme = if self.https { "https" } else { "http" };
        format!("{scheme}://{}", self.authority())
    }
}

const SHOP: Host = Host {
    name: "shop.corp.test",
    port: 443,
    https: true,
};
const API: Host = Host {
    name: "api.corp.test",
    port: 443,
    https: true,
};
const STATIC: Host = Host {
    name: "static.corp.test",
    port: 443,
    https: true,
};
const INTRANET: Host = Host {
    name: "intranet.corp.test",
    port: 8080,
    https: false,
};

/// Which tool an exchange is recorded under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Browsing through the proxy.
    Proxy,
    /// A Ritual attack request.
    Ritual,
    /// A scanner probe.
    Scanner,
}

/// One exchange of a generated session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    /// The recording tool.
    pub source: Source,
    /// HTTPS target.
    pub https: bool,
    /// Target host.
    pub host: String,
    /// Target port.
    pub port: u16,
    /// Start time, seconds since the Unix epoch.
    pub started: u64,
    /// The raw request.
    pub request: Vec<u8>,
    /// The raw response; `None` for a failed exchange.
    pub response: Option<Vec<u8>>,
}

/// What the next exchange is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Page,
    Api,
    Asset,
    Gzip,
    Binary,
    Form,
    Failed,
    /// Burst number, position in the burst.
    Ritual(u32, u32),
    /// Burst number, position in the burst.
    Scanner(u32, u32),
}

/// A body served again and again.
#[derive(Debug, Clone)]
struct Asset {
    path: String,
    content_type: &'static str,
    etag: String,
    body: Vec<u8>,
}

/// `Thu, 01 Jan 2026 00:00:00 GMT` and `2026-01-01T00:00:00Z` for `secs`.
pub fn dates(secs: u64) -> (String, String) {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = secs / 86_400;
    let (h, m, s) = (secs / 3600 % 24, secs / 60 % 60, secs % 60);
    // Civil date from a day count (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    let weekday = DAYS.get((days % 7) as usize).copied().unwrap_or("Thu");
    let name = MONTHS
        .get((month as usize).saturating_sub(1))
        .copied()
        .unwrap_or("Jan");
    (
        format!("{weekday}, {day:02} {name} {year} {h:02}:{m:02}:{s:02} GMT"),
        format!("{year}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}Z"),
    )
}

/// The site layout around every page: (top, bottom), several KiB together.
fn layout(rng: &mut Rng, site: &Host) -> (Vec<u8>, Vec<u8>) {
    let mut top = String::from("<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    for i in 0..4 {
        top.push_str(&format!(
            "<link rel=\"stylesheet\" href=\"https://static.corp.test/static/theme.{i}.css\">\n"
        ));
    }
    top.push_str("<style>\n");
    for _ in 0..40 {
        top.push_str(&format!(
            ".{}-{} {{ margin: 0 {}px; padding: {}px; color: #{}; }}\n",
            rng.word(),
            rng.word(),
            rng.below(24),
            rng.below(16),
            rng.hex(6)
        ));
    }
    top.push_str("</style>\n</head>\n<body>\n<header class=\"site-header\">\n<nav>\n<ul>\n");
    for i in 0..60 {
        let w = rng.word();
        top.push_str(&format!(
            "<li><a href=\"{}/category/{w}-{i}\" class=\"nav-link\">{w} {}</a></li>\n",
            site.origin(),
            rng.word()
        ));
    }
    top.push_str("</ul>\n</nav>\n</header>\n");
    let mut bottom = String::from("<footer class=\"site-footer\">\n<ul>\n");
    for i in 0..30 {
        bottom.push_str(&format!(
            "<li><a href=\"/about/{}-{i}\">{}</a></li>\n",
            rng.word(),
            rng.words(3, " ")
        ));
    }
    bottom.push_str("</ul>\n<script>\n");
    for _ in 0..20 {
        bottom.push_str(&format!(
            "window.{}_{} = function (a, b) {{ return a.{}(b) || \"{}\"; }};\n",
            rng.word(),
            rng.word(),
            rng.word(),
            rng.words(2, " ")
        ));
    }
    bottom.push_str("</script>\n</footer>\n</body>\n</html>\n");
    (top.into_bytes(), bottom.into_bytes())
}

/// A script- or stylesheet-like text of about `len` bytes.
fn asset_text(rng: &mut Rng, len: usize, css: bool) -> Vec<u8> {
    let mut out = String::with_capacity(len + 128);
    while out.len() < len {
        if css {
            out.push_str(&format!(
                ".{}-{}{{margin:0 {}px;color:#{};display:flex;border:{}px solid}}\n",
                rng.word(),
                rng.word(),
                rng.below(32),
                rng.hex(6),
                rng.below(4)
            ));
        } else {
            out.push_str(&format!(
                "function {}_{}(a,b){{var c=a.{}(b);return c&&c.{}?c.{}(\"{}\"):null}}\n",
                rng.word(),
                rng.word(),
                rng.word(),
                rng.word(),
                rng.word(),
                rng.words(2, " ")
            ));
        }
    }
    out.into_bytes()
}

/// The JSON object of catalogue item `id`: the same for the same id.
fn item_json(seed: u64, id: u64) -> String {
    let mut rng = Rng::new(seed ^ id.wrapping_mul(0xA24B_AED4_963E_E407));
    let (_, created) = dates(SESSION_START - 86_400 * rng.range(30, 400));
    format!(
        "{{\"id\":{id},\"sku\":\"SKU-{id:06}\",\"name\":\"{}\",\"description\":\"{}\",\"price\":\"{}.{:02}\",\"currency\":\"EUR\",\"stock\":{},\"tags\":[\"{}\",\"{}\"],\"created_at\":\"{created}\"}}",
        rng.words(3, " "),
        rng.words_between(12, 30, " "),
        rng.range(1, 900),
        rng.below(100),
        rng.below(250),
        rng.word(),
        rng.word(),
    )
}

/// Percent-encodes what a query value cannot hold.
fn url_encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Escapes text for HTML.
fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// How much the synthetic session repeats itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sharing {
    /// The default corpus: a handful of static assets and one layout per
    /// site, fetched again and again; long bursts.
    High,
    /// The same shape of session with far less repetition: most static
    /// assets, binaries and page layouts are met only one to three times,
    /// endpoints are spread over many more ids, bursts are shorter. A
    /// check that a piece size does not depend on a friendly corpus.
    Low,
}

/// The static asset with number `id` of a low-sharing session: the same
/// for the same seed and id.
fn spread_asset(seed: u64, id: u64) -> Asset {
    let mut rng = Rng::new(seed ^ id.wrapping_add(1).wrapping_mul(0xD6E8_FEB8_6659_FD93));
    let css = id % 3 == 2;
    let tag = rng.hex(8);
    let kib = rng.range(20, 200) as usize;
    Asset {
        path: if css {
            format!("/static/theme.{tag}.css")
        } else {
            format!("/static/app.{tag}.js")
        },
        content_type: if css {
            "text/css; charset=utf-8"
        } else {
            "application/javascript; charset=utf-8"
        },
        etag: format!("\"{}\"", rng.hex(16)),
        body: asset_text(&mut rng, kib * 1024, css),
    }
}

/// The binary (image or font) with number `id` of a low-sharing session.
fn spread_binary(seed: u64, id: u64) -> Asset {
    let mut rng = Rng::new(seed ^ id.wrapping_add(1).wrapping_mul(0xCA5A_8263_9512_1157));
    let font = id % 5 >= 3;
    let mut body: Vec<u8> = if font {
        b"wOF2\x00\x01\x00\x00".to_vec()
    } else {
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec()
    };
    let len = rng.range(5, 60) as usize * 1024;
    rng.noise(&mut body, len);
    Asset {
        path: if font {
            format!("/fonts/inter-{id}.woff2")
        } else {
            format!("/img/product-{id}.png")
        },
        content_type: if font { "font/woff2" } else { "image/png" },
        etag: format!("\"{}\"", rng.hex(16)),
        body,
    }
}

/// The seeded synthetic session: an iterator of exchanges.
#[derive(Debug)]
pub struct Synthetic {
    seed: u64,
    sharing: Sharing,
    rng: Rng,
    plan: Vec<Kind>,
    at: usize,
    clock: u64,
    session: String,
    analytics: String,
    layouts: [(Vec<u8>, Vec<u8>); 2],
    assets: Vec<Asset>,
    binaries: Vec<Asset>,
    gzip_pool: Vec<Vec<u8>>,
    dynamic_token: Option<String>,
    /// Low sharing: a slice of the first asset body served (the long
    /// needle; the high-sharing session takes it from its fixed pool).
    long_sample: Option<Vec<u8>>,
}

impl Synthetic {
    /// The default (high-sharing) session of `total` exchanges from `seed`.
    pub fn new(seed: u64, total: usize) -> Self {
        Self::with_sharing(seed, total, Sharing::High)
    }

    /// True for a low-sharing session.
    fn low(&self) -> bool {
        self.sharing == Sharing::Low
    }

    /// In a low-sharing session: how many distinct things a kind of
    /// request is spread over, so each is met about `per` times less often
    /// than the session is long (at least `least`).
    fn spread(&self, per: usize, least: u64) -> u64 {
        ((self.plan.len() / per.max(1)) as u64).max(least)
    }

    /// A session of `total` exchanges from `seed`. With [`Sharing::High`]
    /// the bytes are exactly those of [`Synthetic::new`].
    pub fn with_sharing(seed: u64, total: usize, sharing: Sharing) -> Self {
        let mut rng = Rng::new(seed);
        let session = rng.hex(32);
        let analytics = format!("{}.{}", rng.range(100_000_000, 999_999_999), SESSION_START);
        let layouts = [layout(&mut rng, &SHOP), layout(&mut rng, &INTRANET)];
        let mut assets = Vec::new();
        for (i, kib) in [20usize, 35, 60, 90, 140, 200, 28, 75]
            .into_iter()
            .enumerate()
        {
            let css = i % 3 == 2;
            let tag = rng.hex(8);
            assets.push(Asset {
                path: if css {
                    format!("/static/theme.{tag}.css")
                } else {
                    format!("/static/app.{tag}.js")
                },
                content_type: if css {
                    "text/css; charset=utf-8"
                } else {
                    "application/javascript; charset=utf-8"
                },
                etag: format!("\"{}\"", rng.hex(16)),
                body: asset_text(&mut rng, kib * 1024, css),
            });
        }
        let mut binaries = Vec::new();
        for i in 0..10 {
            let font = i >= 6;
            let mut body: Vec<u8> = if font {
                b"wOF2\x00\x01\x00\x00".to_vec()
            } else {
                b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec()
            };
            let len = rng.range(5, 60) as usize * 1024;
            rng.noise(&mut body, len);
            binaries.push(Asset {
                path: if font {
                    format!("/fonts/inter-{i}.woff2")
                } else {
                    format!("/img/product-{i}.png")
                },
                content_type: if font { "font/woff2" } else { "image/png" },
                etag: format!("\"{}\"", rng.hex(16)),
                body,
            });
        }
        let gzip_pool = (0..6)
            .map(|_| {
                let mut body = b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x03".to_vec();
                let len = rng.range(2, 40) as usize * 1024;
                rng.noise(&mut body, len);
                body
            })
            .collect();
        let plan = plan(&mut rng, total, sharing);
        Self {
            seed,
            sharing,
            rng,
            plan,
            at: 0,
            clock: SESSION_START,
            session,
            analytics,
            layouts,
            assets,
            binaries,
            gzip_pool,
            dynamic_token: None,
            long_sample: None,
        }
    }

    /// The fixed needle list for this corpus: label and bytes. Call after
    /// the session has been generated (the dynamic token is one it made).
    pub fn needles(&self) -> Vec<(String, Vec<u8>)> {
        let mut out: Vec<(String, Vec<u8>)> = vec![
            ("common header token".into(), b"content-type".to_vec()),
            ("rare token".into(), RARE_MARKER.as_bytes().to_vec()),
        ];
        if let Some(token) = &self.dynamic_token {
            out.push(("per-response token".into(), token.as_bytes().to_vec()));
        }
        out.push(("1 byte".into(), b"z".to_vec()));
        out.push(("2 bytes".into(), b"id".to_vec()));
        out.push(("absent".into(), b"no-such-needle-xyzzy-42".to_vec()));
        let long = if self.low() {
            self.long_sample.clone()
        } else {
            let first = self.assets.first();
            first
                .and_then(|a| a.body.get(1000..7000))
                .map(<[u8]>::to_vec)
        };
        if let Some(long) = long {
            out.push(("long, from a shared body".into(), long));
        }
        out.push(("mixed case".into(), b"CoNtEnT-LeNgTh: ".to_vec()));
        out
    }

    /// A request head as a browser sends it, with an optional body.
    fn request(
        &mut self,
        host: &Host,
        method: &str,
        path: &str,
        accept: &str,
        extra: &str,
        body: Option<(&str, &[u8])>,
    ) -> Vec<u8> {
        let rotating = self.rng.hex(16);
        let mut out = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {USER_AGENT}\r\nAccept: {accept}\r\n\
             Accept-Language: en-GB,en;q=0.9,de;q=0.7\r\nAccept-Encoding: gzip, deflate, br\r\n\
             Referer: {}/\r\n\
             Cookie: session={}; theme=dark; consent=analytics%3Dyes%26ads%3Dno; _ga=GA1.2.{}; \
             cart=eyJpdGVtcyI6M30; _rt={rotating}\r\n\
             Sec-Fetch-Site: same-origin\r\nSec-Fetch-Mode: cors\r\nConnection: keep-alive\r\n{extra}",
            host.authority(),
            host.origin(),
            self.session,
            self.analytics,
        )
        .into_bytes();
        match body {
            Some((content_type, bytes)) => {
                out.extend_from_slice(
                    format!(
                        "Content-Type: {content_type}\r\nContent-Length: {}\r\n\r\n",
                        bytes.len()
                    )
                    .as_bytes(),
                );
                out.extend_from_slice(bytes);
            }
            None => out.extend_from_slice(b"\r\n"),
        }
        out
    }

    /// A response with the application's usual headers.
    fn response(
        &mut self,
        status: u16,
        reason: &str,
        content_type: Option<&str>,
        extra: &str,
        body: &[u8],
    ) -> Vec<u8> {
        let (date, _) = dates(self.clock);
        let mut out =
            format!("HTTP/1.1 {status} {reason}\r\nDate: {date}\r\nServer: nginx/1.24.0\r\n");
        if let Some(ct) = content_type {
            out.push_str(&format!("Content-Type: {ct}\r\n"));
        }
        if status != 304 {
            out.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        out.push_str(&format!(
            "X-Request-Id: {}\r\n{extra}{SECURITY}\r\n",
            self.rng.hex(32)
        ));
        let mut out = out.into_bytes();
        out.extend_from_slice(body);
        out
    }

    /// A `Set-Cookie` line in `pct` percent of the calls.
    fn maybe_cookie(&mut self, pct: u64) -> String {
        if self.rng.chance(pct) {
            format!(
                "Set-Cookie: _rt={}; Path=/; Secure; HttpOnly; SameSite=Lax\r\n",
                self.rng.hex(16)
            )
        } else {
            String::new()
        }
    }

    /// An HTML page of site `site` (0 shop, 1 intranet): the shared layout
    /// around per-response tokens, `middle`, and content that depends on
    /// `content` only.
    fn page(&mut self, site: usize, title: &str, content: u64, middle: &str) -> Vec<u8> {
        let (_, iso) = dates(self.clock);
        let csrf = self.rng.hex(40);
        let request_id = self.rng.hex(24);
        if self.dynamic_token.is_none() {
            self.dynamic_token = Some(csrf.clone());
        }
        let mut body = Vec::new();
        // Low sharing: many layouts, each around only a few pages.
        let made;
        let (top, bottom) = if self.low() {
            let variant = content % self.spread(8, 4);
            let host = if site == 1 { INTRANET } else { SHOP };
            let salt = (variant + 1).wrapping_mul(0x8CB9_2BA7_2F3D_8DD7) ^ site as u64;
            made = layout(&mut Rng::new(self.seed ^ salt), &host);
            (&made.0, &made.1)
        } else {
            let fixed = self.layouts.get(site).unwrap_or(&self.layouts[0]);
            (&fixed.0, &fixed.1)
        };
        body.extend_from_slice(top);
        body.extend_from_slice(
            format!(
                "<main>\n<!-- request {request_id} rendered {iso} -->\n<h1>{title}</h1>\n\
                 <p class=\"user\">Signed in as j.doe</p>\n\
                 <form method=\"post\" action=\"/account/settings\">\
                 <input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\"></form>\n{middle}"
            )
            .as_bytes(),
        );
        let mut text = Rng::new(self.seed ^ content.wrapping_mul(0x9FB2_1C65_1E98_DF25));
        for i in 0..text.range(12, 30) {
            body.extend_from_slice(
                format!(
                    "<section class=\"card\" id=\"card-{i}\"><h2>{}</h2><p>{}</p>\
                     <a href=\"/products/{}-{}\">{}</a></section>\n",
                    text.words(3, " "),
                    text.words_between(20, 45, " "),
                    text.word(),
                    text.below(4000),
                    text.words(2, " "),
                )
                .as_bytes(),
            );
        }
        body.extend_from_slice(b"</main>\n");
        body.extend_from_slice(bottom);
        body
    }

    /// The exchange for `kind`.
    fn build(&mut self, kind: Kind) -> Exchange {
        let (source, host, request, response) = match kind {
            Kind::Page => self.browse_page(),
            Kind::Api => self.api_call(),
            Kind::Asset => self.asset_fetch(),
            Kind::Gzip => self.gzip_fetch(),
            Kind::Binary => self.binary_fetch(),
            Kind::Form => self.form_post(),
            Kind::Failed => {
                let host = [SHOP, API, INTRANET]
                    .get(self.rng.below(3) as usize)
                    .copied()
                    .unwrap_or(SHOP);
                let path = format!("/health?probe={}", self.rng.below(50));
                let req = self.request(&host, "GET", &path, ACCEPT_ANY, "", None);
                (Source::Proxy, host, req, None)
            }
            Kind::Ritual(burst, n) => self.ritual(burst, n),
            Kind::Scanner(burst, n) => self.scanner(burst, n),
        };
        Exchange {
            source,
            https: host.https,
            host: host.name.to_owned(),
            port: host.port,
            started: self.clock,
            request,
            response,
        }
    }

    fn browse_page(&mut self) -> (Source, Host, Vec<u8>, Option<Vec<u8>>) {
        let intranet = self.rng.chance(25);
        let (host, site) = if intranet { (INTRANET, 1) } else { (SHOP, 0) };
        let pages = if self.low() { self.spread(1, 30) } else { 30 };
        let page = self.rng.below(pages);
        let path = format!("/products/page-{page}?ref=nav&sort={}", self.rng.below(3));
        let req = self.request(&host, "GET", &path, ACCEPT_PAGE, "", None);
        let roll = self.rng.below(100);
        let cookie = self.maybe_cookie(30);
        let html = "text/html; charset=utf-8";
        let resp = if roll < 5 {
            let body = self.page(
                site,
                "Page not found",
                9_000_001,
                "<p>Nothing lives here.</p>\n",
            );
            self.response(404, "Not Found", Some(html), &cookie, &body)
        } else if roll < 8 {
            let extra = format!(
                "Location: /products/page-{}\r\n{cookie}",
                (page + 1) % pages
            );
            self.response(302, "Found", None, &extra, b"")
        } else {
            let title = format!("Catalogue page {page}");
            let body = self.page(site, &title, (u64::from(intranet) << 32) | page, "");
            let extra = format!("Cache-Control: no-store\r\n{cookie}");
            self.response(200, "OK", Some(html), &extra, &body)
        };
        (Source::Proxy, host, req, Some(resp))
    }

    fn api_call(&mut self) -> (Source, Host, Vec<u8>, Option<Vec<u8>>) {
        let (_, iso) = dates(self.clock);
        let request_id = self.rng.hex(24);
        let json = "application/json";
        let roll = self.rng.below(100);
        let (req, status, reason, body) = if roll < 45 {
            // A paginated list; a few are large.
            let per_page = match self.rng.below(100) {
                0..=2 => 500,
                3..=40 => 50,
                _ => 20,
            };
            let pages = if self.low() { 400 } else { 12 };
            let page = self.rng.range(1, pages);
            let path = format!("/api/v1/items?page={page}&per_page={per_page}");
            let req = self.request(&API, "GET", &path, ACCEPT_JSON, "", None);
            let first = (page - 1) * per_page + 1;
            let items: Vec<String> = (first..first + per_page)
                .map(|id| item_json(self.seed, id))
                .collect();
            let body = format!(
                "{{\"request_id\":\"{request_id}\",\"generated_at\":\"{iso}\",\"page\":{page},\"per_page\":{per_page},\"total\":6000,\"items\":[{}],\"next\":\"/api/v1/items?page={}&per_page={per_page}\"}}",
                items.join(","),
                page + 1
            );
            (req, 200, "OK", body)
        } else if roll < 75 {
            let ids = if self.low() { 60_000 } else { 600 };
            let id = self.rng.range(1, ids);
            let path = format!("/api/v1/items/{id}");
            let req = self.request(&API, "GET", &path, ACCEPT_JSON, "", None);
            let body = format!(
                "{{\"request_id\":\"{request_id}\",\"generated_at\":\"{iso}\",\"item\":{}}}",
                item_json(self.seed, id)
            );
            (req, 200, "OK", body)
        } else if roll < 90 {
            let req = self.request(&API, "GET", "/api/v1/me", ACCEPT_JSON, "", None);
            let body = format!(
                "{{\"request_id\":\"{request_id}\",\"generated_at\":\"{iso}\",\"user\":{{\"id\":77,\"name\":\"j.doe\",\"email\":\"j.doe@corp.test\",\"roles\":[\"customer\",\"beta\"],\"preferences\":{{\"theme\":\"dark\",\"language\":\"en-GB\",\"newsletter\":true,\"currency\":\"EUR\",\"saved_filters\":[\"winter linen\",\"copper kitchen\",\"wooden garden\"],\"address\":{{\"street\":\"1 Harbor Lane\",\"city\":\"Example Town\",\"postcode\":\"EX4 MPL\",\"country\":\"GB\"}}}}}}}}"
            );
            (req, 200, "OK", body)
        } else {
            let ids = if self.low() { 60_000 } else { 600 };
            let id = self.rng.range(1, ids);
            let qty = self.rng.range(1, 5);
            let posted = format!("{{\"item\":{id},\"qty\":{qty}}}");
            let req = self.request(
                &API,
                "POST",
                "/api/v1/cart",
                ACCEPT_JSON,
                "Origin: https://shop.corp.test\r\n",
                Some((json, posted.as_bytes())),
            );
            let body = format!(
                "{{\"ok\":true,\"request_id\":\"{request_id}\",\"cart\":{{\"items\":{},\"updated_at\":\"{iso}\"}}}}",
                qty + 2
            );
            (req, 201, "Created", body)
        };
        let extra = format!(
            "Cache-Control: no-store\r\nVary: Origin\r\n{}",
            self.maybe_cookie(10)
        );
        let resp = self.response(status, reason, Some(json), &extra, body.as_bytes());
        (Source::Proxy, API, req, Some(resp))
    }

    fn asset_fetch(&mut self) -> (Source, Host, Vec<u8>, Option<Vec<u8>>) {
        let asset = if self.low() {
            // About two fetches per asset.
            let id = self.rng.below(self.spread(10, 8));
            Some(spread_asset(self.seed, id))
        } else {
            let i = self.rng.below(self.assets.len() as u64) as usize;
            self.assets.get(i).cloned()
        };
        let Some(asset) = asset else {
            return self.browse_page();
        };
        let cached = self.rng.chance(20);
        if self.low() && !cached && self.long_sample.is_none() {
            self.long_sample = asset.body.get(1000..7000).map(<[u8]>::to_vec);
        }
        let conditional = if cached {
            format!("If-None-Match: {}\r\n", asset.etag)
        } else {
            String::new()
        };
        let req = self.request(&STATIC, "GET", &asset.path, ACCEPT_ANY, &conditional, None);
        let extra = format!(
            "ETag: {}\r\nCache-Control: public, max-age=31536000, immutable\r\n\
             Last-Modified: Mon, 15 Dec 2025 09:30:00 GMT\r\nAge: {}\r\nAccept-Ranges: bytes\r\n{}",
            asset.etag,
            self.rng.below(86_400),
            self.maybe_cookie(10)
        );
        let resp = if cached {
            self.response(304, "Not Modified", None, &extra, b"")
        } else {
            self.response(200, "OK", Some(asset.content_type), &extra, &asset.body)
        };
        (Source::Proxy, STATIC, req, Some(resp))
    }

    fn gzip_fetch(&mut self) -> (Source, Host, Vec<u8>, Option<Vec<u8>>) {
        let again = if self.low() { 5 } else { 25 };
        let body = if self.rng.chance(again) {
            let i = self.rng.below(self.gzip_pool.len() as u64) as usize;
            self.gzip_pool.get(i).cloned().unwrap_or_default()
        } else {
            let mut body = b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x03".to_vec();
            let len = self.rng.range(2, 40) as usize * 1024;
            self.rng.noise(&mut body, len);
            body
        };
        let path = format!("/export/report-{}.json", self.rng.below(200));
        let req = self.request(&SHOP, "GET", &path, ACCEPT_JSON, "", None);
        let resp = self.response(
            200,
            "OK",
            Some("application/json"),
            "Content-Encoding: gzip\r\nVary: Accept-Encoding\r\n",
            &body,
        );
        (Source::Proxy, SHOP, req, Some(resp))
    }

    fn binary_fetch(&mut self) -> (Source, Host, Vec<u8>, Option<Vec<u8>>) {
        let asset = if self.low() {
            let id = self.rng.below(self.spread(25, 10));
            Some(spread_binary(self.seed, id))
        } else {
            let i = self.rng.below(self.binaries.len() as u64) as usize;
            self.binaries.get(i).cloned()
        };
        let Some(asset) = asset else {
            return self.browse_page();
        };
        let req = self.request(&STATIC, "GET", &asset.path, ACCEPT_ANY, "", None);
        let extra = format!(
            "ETag: {}\r\nCache-Control: public, max-age=604800\r\nAge: {}\r\n",
            asset.etag,
            self.rng.below(86_400)
        );
        let resp = self.response(200, "OK", Some(asset.content_type), &extra, &asset.body);
        (Source::Proxy, STATIC, req, Some(resp))
    }

    fn form_post(&mut self) -> (Source, Host, Vec<u8>, Option<Vec<u8>>) {
        let posted = format!(
            "csrf_token={}&display_name=J+Doe&email=j.doe%40corp.test&newsletter=on&bio={}",
            self.rng.hex(40),
            self.rng.words(20, "+")
        );
        let req = self.request(
            &SHOP,
            "POST",
            "/account/settings",
            ACCEPT_PAGE,
            "Origin: https://shop.corp.test\r\n",
            Some(("application/x-www-form-urlencoded", posted.as_bytes())),
        );
        let cookie = self.maybe_cookie(50);
        let resp = if self.rng.chance(60) {
            let extra = format!("Location: /account/settings?saved=1\r\n{cookie}");
            self.response(302, "Found", None, &extra, b"")
        } else {
            let body = self.page(0, "Account settings", 9_000_002, "<p>Settings saved.</p>\n");
            self.response(200, "OK", Some("text/html; charset=utf-8"), &cookie, &body)
        };
        (Source::Proxy, SHOP, req, Some(resp))
    }

    /// A Ritual-style request: one value changes, the answer reflects it.
    fn ritual(&mut self, burst: u32, n: u32) -> (Source, Host, Vec<u8>, Option<Vec<u8>>) {
        let html = "text/html; charset=utf-8";
        if burst.is_multiple_of(2) {
            let posted = format!(
                "username=user{n:04}&password=candidate-{n:04}&csrf_token={}",
                self.rng.hex(40)
            );
            let req = self.request(
                &SHOP,
                "POST",
                "/login",
                ACCEPT_PAGE,
                "Origin: https://shop.corp.test\r\n",
                Some(("application/x-www-form-urlencoded", posted.as_bytes())),
            );
            let resp = if n % 97 == 96 {
                self.response(302, "Found", None, "Location: /account\r\n", b"")
            } else {
                let middle = format!("<p class=\"error\">Invalid credentials for user{n:04}</p>\n");
                let body = self.page(0, "Sign in", 9_000_003, &middle);
                self.response(200, "OK", Some(html), "Cache-Control: no-store\r\n", &body)
            };
            (Source::Ritual, SHOP, req, Some(resp))
        } else {
            let path = format!("/search?q=term-{n:04}&page=1");
            let req = self.request(&SHOP, "GET", &path, ACCEPT_PAGE, "", None);
            let middle = format!("<p class=\"empty\">No results for <b>term-{n:04}</b></p>\n");
            let body = self.page(0, "Search", 9_000_004, &middle);
            let resp = self.response(200, "OK", Some(html), "Cache-Control: no-store\r\n", &body);
            (Source::Ritual, SHOP, req, Some(resp))
        }
    }

    /// A scanner-style probe: a benign marker in a few shapes.
    fn scanner(&mut self, burst: u32, n: u32) -> (Source, Host, Vec<u8>, Option<Vec<u8>>) {
        let probe = match n % 6 {
            0 => format!("hxprobe{n}"),
            1 => format!("hxprobe{n}'"),
            2 => format!("hxprobe{n}\""),
            3 => format!("hxprobe{n}<b>"),
            4 => format!("hxprobe{n}\r\nx"),
            _ => format!("{{{{hxprobe{n}}}}}"),
        };
        let encoded = url_encode(&probe);
        if burst.is_multiple_of(2) {
            let path = format!("/search?q={encoded}&page=1");
            let req = self.request(&SHOP, "GET", &path, ACCEPT_PAGE, "", None);
            let html = "text/html; charset=utf-8";
            let resp = if n % 6 == 3 {
                let body = self.page(
                    0,
                    "Bad request",
                    9_000_005,
                    "<p>The request was refused.</p>\n",
                );
                self.response(400, "Bad Request", Some(html), "", &body)
            } else {
                let middle = format!(
                    "<p class=\"empty\">No results for <b>{}</b></p>\n",
                    html_escape(&probe)
                );
                let body = self.page(0, "Search", 9_000_004, &middle);
                self.response(200, "OK", Some(html), "Cache-Control: no-store\r\n", &body)
            };
            (Source::Scanner, SHOP, req, Some(resp))
        } else {
            let path = format!("/api/v1/items?filter={encoded}");
            let req = self.request(&API, "GET", &path, ACCEPT_JSON, "", None);
            let request_id = self.rng.hex(24);
            let (status, reason, body) = if n % 6 == 1 {
                (
                    500,
                    "Internal Server Error",
                    format!("{{\"error\":\"internal\",\"trace_id\":\"{request_id}\"}}"),
                )
            } else {
                (
                    200,
                    "OK",
                    format!(
                        "{{\"request_id\":\"{request_id}\",\"filter\":\"{}\",\"items\":[]}}",
                        probe
                            .replace('\\', "\\\\")
                            .replace('"', "\\\"")
                            .replace("\r\n", "\\r\\n")
                    ),
                )
            };
            let resp = self.response(
                status,
                reason,
                Some("application/json"),
                "",
                body.as_bytes(),
            );
            (Source::Scanner, API, req, Some(resp))
        }
    }
}

/// The order of the session: browsing with bursts laid over it.
fn plan(rng: &mut Rng, total: usize, sharing: Sharing) -> Vec<Kind> {
    let mut plan: Vec<Kind> = (0..total)
        .map(|_| match rng.below(100) {
            0..=25 => Kind::Page,
            26..=55 => Kind::Api,
            56..=77 => Kind::Asset,
            78..=83 => Kind::Gzip,
            84..=90 => Kind::Binary,
            91..=97 => Kind::Form,
            _ => Kind::Failed,
        })
        .collect();
    let mut lay = |start_pct: usize, len: usize, kind: &dyn Fn(u32) -> Kind| {
        let start = total * start_pct / 100;
        for n in 0..len {
            if let Some(slot) = plan.get_mut(start + n) {
                *slot = kind(n as u32);
            }
        }
    };
    let low = sharing == Sharing::Low;
    let ritual = if low {
        (total / 80).clamp(4, 80)
    } else {
        (total / 16).clamp(4, 400)
    };
    lay(30, ritual, &|n| Kind::Ritual(0, n));
    lay(55, ritual, &|n| Kind::Ritual(1, n));
    let scanner = if low {
        (total / 200).clamp(3, 30)
    } else {
        (total / 50).clamp(3, 150)
    };
    lay(20, scanner, &|n| Kind::Scanner(0, n));
    lay(45, scanner, &|n| Kind::Scanner(1, n));
    lay(75, scanner, &|n| Kind::Scanner(2, n));
    plan
}

/// Inserts `line` (a header line without its terminator) after the start
/// line of `message`.
fn add_header(message: &mut Vec<u8>, line: &str) {
    if let Some(at) = message.iter().position(|&b| b == b'\n') {
        let mut insert = line.as_bytes().to_vec();
        insert.extend_from_slice(b"\r\n");
        message.splice(at + 1..at + 1, insert);
    }
}

impl Iterator for Synthetic {
    type Item = Exchange;

    fn next(&mut self) -> Option<Exchange> {
        let kind = self.plan.get(self.at).copied()?;
        let burst = matches!(kind, Kind::Ritual(..) | Kind::Scanner(..));
        self.clock += self.rng.below(if burst { 2 } else { 4 });
        let mut exchange = self.build(kind);
        // The rare token: in two messages of the whole session.
        let total = self.plan.len();
        if self.at == total / 3 || self.at + 1 == total {
            let note = format!("X-Debug-Note: {RARE_MARKER}");
            match exchange.response.as_mut() {
                Some(resp) => add_header(resp, &note),
                None => add_header(&mut exchange.request, &note),
            }
        }
        self.at += 1;
        Some(exchange)
    }
}

/// A current-thread runtime for the store and the demo shop.
fn runtime() -> Res<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the async runtime: {e}"))
}

/// The history row for `x`.
fn entry(x: Exchange) -> NewEntry {
    let scheme = if x.https { Scheme::Https } else { Scheme::Http };
    let failed = x.response.is_none();
    let mut e = NewEntry::new(
        match x.source {
            Source::Proxy => ToolSource::Proxy,
            Source::Ritual => ToolSource::Ritual,
            Source::Scanner => ToolSource::Scanner,
        },
        Target::new(scheme, x.host, x.port),
        HttpMessage::request(x.request),
        x.response.map(HttpMessage::response),
    );
    e.started = SystemTime::UNIX_EPOCH + Duration::from_secs(x.started);
    if failed {
        e.outcome = HistoryOutcome::Failed;
        e.error = Some("connect: connection refused".to_owned());
    }
    e
}

/// Writes `exchanges` into a new history database at `path` through the
/// real store, then folds the WAL into the file so a read-only reader sees
/// every row. Returns the number of rows written.
pub fn write_db(path: &Path, exchanges: impl Iterator<Item = Exchange>) -> Res<u64> {
    let rt = runtime()?;
    let rows = rt.block_on(async {
        let store = HistoryStore::open(path.to_path_buf(), StoreOptions::default())
            .await
            .map_err(|e| format!("cannot create the temporary history database: {e}"))?;
        let mut rows = 0u64;
        let mut batch = Vec::with_capacity(BATCH);
        let mut exchanges = exchanges.peekable();
        while exchanges.peek().is_some() {
            batch.extend(exchanges.by_ref().take(BATCH).map(entry));
            rows += batch.len() as u64;
            store
                .insert(std::mem::take(&mut batch))
                .await
                .map_err(|e| format!("cannot insert into the temporary history database: {e}"))?;
        }
        drop(store);
        Ok::<u64, String>(rows)
    })?;
    drop(rt);
    // Our own temporary file: checkpoint it so nothing is left in a WAL.
    let conn = rusqlite::Connection::open(path)
        .map_err(|e| format!("cannot reopen the temporary database: {e}"))?;
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .map_err(|e| format!("cannot checkpoint the temporary database: {e}"))?;
    drop(conn);
    Ok(rows)
}

/// Plays the example project's session against a demo shop on loopback
/// and returns its twenty exchanges.
pub fn example_exchanges() -> Res<Vec<Exchange>> {
    let rt = runtime()?;
    rt.block_on(async {
        let shop = DemoShop::start(ShopConfig {
            preferred_port: 0,
            ..ShopConfig::default()
        })
        .map_err(|e| format!("cannot start the demo shop: {e}"))?;
        let addr: SocketAddr = shop.local_addr();
        let client = Client::new(ClientConfig {
            connect: ConnectPolicy::LoopbackOnly,
            read_timeout: Duration::from_secs(10),
            ..ClientConfig::default()
        })
        .map_err(|e| format!("cannot build the loopback client: {e}"))?;
        let played = play_session(&client, addr)
            .await
            .map_err(|e| format!("the demo session failed: {e}"))?;
        shop.stop().await;
        Ok(played
            .into_iter()
            .enumerate()
            .map(|(i, x)| Exchange {
                source: Source::Proxy,
                https: false,
                host: addr.ip().to_string(),
                port: addr.port(),
                started: SESSION_START + i as u64,
                request: x.request.as_bytes().to_vec(),
                response: Some(x.response.as_bytes().to_vec()),
            })
            .collect())
    })
}

/// The fixed needle list for the example session: label and bytes.
pub fn example_needles(exchanges: &[Exchange]) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = vec![
        ("common header token".into(), b"content-type".to_vec()),
        ("rare token".into(), b"ValueError".to_vec()),
        ("session token".into(), b"sid=demo-0001".to_vec()),
        ("1 byte".into(), b"z".to_vec()),
        ("2 bytes".into(), b"id".to_vec()),
        ("absent".into(), b"no-such-needle-xyzzy-42".to_vec()),
        ("mixed case".into(), b"CoNtEnT-LeNgTh: ".to_vec()),
    ];
    // The long needle: the middle of the largest response (the session's
    // bodies are small, so it may be shorter than a large piece).
    let largest = exchanges
        .iter()
        .filter_map(|x| x.response.as_deref())
        .max_by_key(|r| r.len());
    if let Some(r) = largest {
        let len = (r.len() / 2).min(6000);
        let start = (r.len() - len) / 2;
        if let Some(long) = r.get(start..start + len).filter(|l| l.len() > 16) {
            out.push(("long, from the largest response".into(), long.to_vec()));
        }
    }
    out
}
