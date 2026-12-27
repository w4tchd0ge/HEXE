//! Kinds: which held messages are "the same thing again", and the rules
//! that let a kind pass.
//!
//! A [`RequestKind`] is a request's method, where it goes and its path with
//! the parts that name one object folded (`GET /api/orders/7` and
//! `/api/orders/8` are one kind, `GET /api/orders/*`). The query is not
//! part of it. A [`PassRule`] is tested against the kind alone, so a rule
//! made from a group passes exactly what the group would have listed.
//!
//! Everything here is what a client wrote: lossy UTF-8, bounded
//! ([`MAX_KIND_PATH`]), and to be escaped before it is drawn.

use std::fmt;

use crate::http::HttpMessage;
use crate::net::Target;

/// Longest path a kind keeps, in bytes. Longer ones are cut and end in `…`:
/// they are one kind when they agree up to there.
pub const MAX_KIND_PATH: usize = 2048;

/// Fewest characters of a hexadecimal path segment read as an object's id.
const MIN_HEX_ID: usize = 16;

/// What makes two requests the same kind.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestKind {
    /// Messages of a WebSocket opened at this path, not the request itself.
    pub ws: bool,
    /// The request method (`GET`; the handshake's for a WebSocket).
    pub method: String,
    /// Where it really goes: `scheme://host[:port]`, the host in lower case.
    pub origin: String,
    /// The path, ids folded to `*`, without the query.
    pub path: String,
}

impl RequestKind {
    /// The kind of `request` on its way to `target`.
    pub fn of(target: &Target, request: &HttpMessage) -> Self {
        let method = request
            .method()
            .map(|m| String::from_utf8_lossy(m).into_owned())
            .unwrap_or_default();
        Self {
            ws: false,
            method,
            origin: target.to_string().to_ascii_lowercase(),
            path: fold_path(request.path().unwrap_or(b"/")),
        }
    }

    /// The kind of the messages on the WebSocket `handshake` opened.
    pub fn of_socket(target: &Target, handshake: &HttpMessage) -> Self {
        Self {
            ws: true,
            ..Self::of(target, handshake)
        }
    }

    /// The host (and port) without the scheme.
    pub fn host(&self) -> &str {
        self.origin
            .split_once("://")
            .map_or(self.origin.as_str(), |(_, h)| h)
    }

    /// The rules that would let this kind pass, the narrowest first: the
    /// kind itself, everything under its first folder, its whole host,
    /// every request with its method. A path that leaves its folder again
    /// ([`PassRule::Under`]) has no folder to offer.
    pub fn widths(&self) -> Vec<PassRule> {
        let mut out = vec![PassRule::Kind(self.clone())];
        if let Some(folder) = first_folder(&self.path).filter(|_| stays_put(&self.path)) {
            out.push(PassRule::Under {
                origin: self.origin.clone(),
                folder: folder.to_owned(),
            });
        }
        out.push(PassRule::Origin(self.origin.clone()));
        if !self.ws {
            out.push(PassRule::Method(self.method.clone()));
        }
        out
    }
}

impl fmt::Display for RequestKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = if self.ws { "WS" } else { &self.method };
        write!(f, "{what} {}", self.path)
    }
}

/// `/api/` of `/api/orders/*`; `None` for a path with one segment.
fn first_folder(path: &str) -> Option<&str> {
    let end = path.strip_prefix('/')?.find('/')? + 2;
    path.get(..end).filter(|f| f.len() > 2)
}

/// False when `path` may be about something else than its folders say: a
/// server that resolves `/static/../admin` (or `%2e%2e`, `..;`, `..%2f`,
/// a backslash) answers for `/admin`, and nobody sees how a cut path ends.
fn stays_put(path: &str) -> bool {
    if path.ends_with('…') {
        return false;
    }
    // Decoded twice: a proxy in front of the server may decode once more.
    let plain = decode_dots(&decode_dots(path));
    !plain.split(['/', '\\']).any(|segment| {
        let name = segment.split(';').next().unwrap_or(segment);
        name == "." || name == ".."
    })
}

/// `path` with the escapes decoded that matter to [`stays_put`].
fn decode_dots(path: &str) -> String {
    let mut out = path.replace("%25", "%");
    for (hex, plain) in [
        ("%2e", "."),
        ("%2E", "."),
        ("%2f", "/"),
        ("%2F", "/"),
        ("%5c", "\\"),
        ("%5C", "\\"),
        ("%3b", ";"),
        ("%3B", ";"),
    ] {
        out = out.replace(hex, plain);
    }
    out
}

/// `path` with every segment that names one object replaced by `*`.
fn fold_path(path: &[u8]) -> String {
    let cut = path.len() > MAX_KIND_PATH;
    let path = path.get(..MAX_KIND_PATH).unwrap_or(path);
    let text = String::from_utf8_lossy(path);
    let mut out = String::with_capacity(text.len());
    for (i, segment) in text.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        out.push_str(if is_id(segment) { "*" } else { segment });
    }
    if cut {
        out.push('…');
    }
    out
}

/// A number, a UUID, or a long hexadecimal string.
fn is_id(segment: &str) -> bool {
    if segment.is_empty() {
        return false;
    }
    if segment.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    let hex = segment.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    let digits = segment.bytes().filter(u8::is_ascii_hexdigit).count();
    // A digit in it: `deadbeef…` made of letters only is rare, a long
    // English word made of a-f does not exist, but be sure.
    hex && digits >= MIN_HEX_ID && segment.bytes().any(|b| b.is_ascii_digit())
}

/// What passes without stopping, although intercept is on.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum PassRule {
    /// One kind.
    Kind(RequestKind),
    /// Everything under a folder of one origin, sockets included. Never a
    /// path that may lead out of the folder again (`/api/../admin`), and
    /// never one too long to be seen whole.
    Under {
        /// `scheme://host[:port]`.
        origin: String,
        /// The folder with both slashes: `/api/`.
        folder: String,
    },
    /// Everything to one origin, sockets included.
    Origin(String),
    /// Every request with this method, wherever it goes.
    Method(String),
}

impl PassRule {
    /// Whether messages of `kind` pass.
    pub fn matches(&self, kind: &RequestKind) -> bool {
        match self {
            Self::Kind(k) => k == kind,
            Self::Under { origin, folder } => {
                *origin == kind.origin
                    && kind.path.starts_with(folder.as_str())
                    && stays_put(&kind.path)
            }
            Self::Origin(origin) => *origin == kind.origin,
            Self::Method(method) => !kind.ws && *method == kind.method,
        }
    }
}

/// Identifies one pass rule for as long as it stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PassId(pub u64);

/// A pass rule in force.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pass {
    /// Its id, to take it back.
    pub id: PassId,
    /// What passes.
    pub rule: PassRule,
    /// How many messages it let through so far.
    pub passed: u64,
}

/// A kind of request the proxy saw lately.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenKind {
    /// The kind.
    pub kind: RequestKind,
    /// How many of it, held or not.
    pub count: u64,
    /// Whether one would stop now, with intercept on.
    pub stops: bool,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::net::Scheme;
    use proptest::prelude::*;

    fn kind(method: &str, path: &str) -> RequestKind {
        let t = Target::new(Scheme::Http, "Shop.localhost", 80);
        let raw = format!("{method} {path} HTTP/1.1\r\nHost: x\r\n\r\n");
        RequestKind::of(&t, &HttpMessage::request(raw.into_bytes()))
    }

    #[test]
    fn ids_fold_and_the_query_is_not_part_of_a_kind() {
        for (path, want) in [
            ("/", "/"),
            ("/api/orders/7?x=1", "/api/orders/*"),
            ("/api/orders/7/items/12", "/api/orders/*/items/*"),
            ("/v2/users", "/v2/users"),
            ("/u/123e4567-e89b-12d3-a456-426614174000", "/u/*"),
            ("/o/65a1b2c3d4e5f60718293a4b", "/o/*"),
            ("/deadbeef/cafe", "/deadbeef/cafe"),
            ("/a//b/", "/a//b/"),
        ] {
            assert_eq!(kind("GET", path).path, want, "{path}");
        }
        assert_eq!(kind("GET", "/a?b=1"), kind("GET", "/a?b=2"));
        assert_ne!(kind("GET", "/a"), kind("POST", "/a"));
        assert_eq!(kind("GET", "/a").origin, "http://shop.localhost");
    }

    /// The kind goes by where the request is sent, not by the URL a client
    /// wrote into the request line.
    #[test]
    fn an_absolute_form_request_is_of_the_kind_of_its_real_target() {
        let k = kind("GET", "http://other.example/a/5");
        assert_eq!(k.origin, "http://shop.localhost");
        assert_eq!(k.path, "/a/*");
    }

    #[test]
    fn a_rule_passes_its_kind_and_the_wider_ones_more() {
        let poll = kind("GET", "/api/poll");
        let widths = poll.widths();
        assert_eq!(widths.len(), 4);
        assert!(widths.iter().all(|r| r.matches(&poll)));
        let hits = |k: &RequestKind| widths.iter().map(|r| r.matches(k)).collect::<Vec<_>>();
        assert_eq!(hits(&kind("POST", "/api/cart")), [false, true, true, false]);
        assert_eq!(hits(&kind("GET", "/apis")), [false, false, true, true]);
        // One segment: no folder to widen to.
        assert_eq!(kind("GET", "/search").widths().len(), 3);
        // A socket's messages are not requests with its handshake's method.
        let mut ws = poll.clone();
        ws.ws = true;
        assert_eq!(hits(&ws), [false, true, true, false]);
        assert_eq!(ws.to_string(), "WS /api/poll");
    }

    /// A folder's rule passes what is in the folder, not what only starts
    /// like it: such a path stops, and has no folder rule to offer.
    #[test]
    fn a_path_that_leaves_the_folder_is_not_under_it() {
        let widths = kind("GET", "/static/app").widths();
        let Some(under) = widths.iter().find(|r| matches!(r, PassRule::Under { .. })) else {
            panic!("no folder rule");
        };
        let long = format!("/static/{}", "a".repeat(MAX_KIND_PATH));
        for path in [
            "/static/../admin",
            "/static/..",
            "/static/./x",
            "/static/%2e%2e/admin",
            "/static/%2E./admin",
            "/static/..%2fadmin",
            "/static/..%5Cadmin",
            "/static/..\\admin",
            "/static/..;/admin",
            "/static/..;a=1/admin",
            "/static/%252e%252e/admin",
            &long,
        ] {
            let k = kind("GET", path);
            assert!(!under.matches(&k), "{path}");
            let offered = k.widths();
            assert!(
                !offered.iter().any(|r| matches!(r, PassRule::Under { .. })),
                "{path}"
            );
            assert!(offered.iter().all(|r| r.matches(&k)), "{path}");
        }
        for path in [
            "/static/a..b",
            "/static/.well-known/x",
            "/static/...",
            "/static/a%2eb",
        ] {
            assert!(under.matches(&kind("GET", path)), "{path}");
        }
    }

    #[test]
    fn a_huge_path_is_bounded_and_still_its_own_kind() {
        let a = kind("GET", &format!("/{}", "a".repeat(100_000)));
        assert!(a.path.len() <= MAX_KIND_PATH + '…'.len_utf8());
        assert_eq!(a, kind("GET", &format!("/{}", "a".repeat(90_000))));
        assert_ne!(a, kind("GET", &format!("/{}", "a".repeat(100))));
    }

    proptest! {
        /// Whatever a client writes: no panic, bounded, and the kind's own
        /// rule passes it.
        #[test]
        fn any_request_has_a_kind(raw in proptest::collection::vec(any::<u8>(), 0..400)) {
            let t = Target::new(Scheme::Https, "h", 443);
            let k = RequestKind::of(&t, &HttpMessage::request(raw));
            // Lossy decoding turns one byte into at most three.
            prop_assert!(k.path.len() <= 3 * MAX_KIND_PATH + 3);
            for r in k.widths() {
                prop_assert!(r.matches(&k));
            }
        }
    }
}
