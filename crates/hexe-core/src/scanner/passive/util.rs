//! Small, panic-free helpers the native passive built-ins share: header
//! lookups with spans, the media type, a `Set-Cookie` reader that keeps
//! attribute spans, percent-decoding, entropy and same-site.

use crate::http::{HttpMessage, Span};

use super::rules::capped_body;

/// One header line: its whole line, its value span and value bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HeaderLine<'a> {
    /// The whole line (name through value).
    pub line: Span,
    /// The value.
    pub value_span: Span,
    /// The value's bytes.
    pub value: &'a [u8],
}

/// Every line of header `name` (case-insensitive).
pub(crate) fn lines<'a>(msg: &'a HttpMessage, name: &str) -> Vec<HeaderLine<'a>> {
    msg.headers_named(name)
        .map(|h| HeaderLine {
            line: h.line,
            value_span: h.value,
            value: msg.span_bytes(h.value),
        })
        .collect()
}

/// The first line of header `name`.
pub(crate) fn first<'a>(msg: &'a HttpMessage, name: &str) -> Option<HeaderLine<'a>> {
    lines(msg, name).into_iter().next()
}

/// The response's media type, lower-cased, parameters dropped.
pub(crate) fn media_type(msg: &HttpMessage) -> Option<String> {
    msg.header_value("content-type").map(|v| {
        String::from_utf8_lossy(v)
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
    })
}

/// True for an HTML response.
pub(crate) fn is_html(msg: &HttpMessage) -> bool {
    media_type(msg).is_some_and(|m| m == "text/html" || m == "application/xhtml+xml")
}

/// True for a JSON response (`application/json`, `…+json`).
pub(crate) fn is_json(msg: &HttpMessage) -> bool {
    media_type(msg).is_some_and(|m| m == "application/json" || m.ends_with("+json"))
}

/// The body a native check reads (capped) and its offset.
pub(crate) fn body(msg: &HttpMessage) -> (&[u8], usize) {
    capped_body(msg)
}

/// ASCII case-insensitive search for `needle` in `hay`.
pub(crate) fn find_ci(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

/// Plain search for `needle` in `hay`.
pub(crate) fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// One attribute of a `Set-Cookie` value.
#[derive(Debug, Clone)]
pub(crate) struct CookieAttr {
    /// Lower-cased name.
    pub name: String,
    /// The value, trimmed (empty for a flag).
    pub value: String,
    /// Its span in the message.
    pub span: Span,
}

/// One `Set-Cookie` header, read leniently (odd case and spacing).
#[derive(Debug, Clone)]
pub(crate) struct SetCookie {
    /// The whole header line.
    pub line: Span,
    /// The cookie name.
    pub name: String,
    /// The cookie value.
    pub value: String,
    /// The attributes, in order.
    pub attrs: Vec<CookieAttr>,
}

impl SetCookie {
    /// The first attribute named `name` (lower case).
    pub fn attr(&self, name: &str) -> Option<&CookieAttr> {
        self.attrs.iter().find(|a| a.name == name)
    }

    /// True when the flag or attribute `name` is present.
    pub fn has(&self, name: &str) -> bool {
        self.attr(name).is_some()
    }

    /// True for a cookie that deletes itself (empty value, `Max-Age` ≤ 0,
    /// or an `Expires` in the past).
    pub fn is_deletion(&self) -> bool {
        if self.value.is_empty() {
            return true;
        }
        if let Some(a) = self.attr("max-age") {
            if a.value.trim().parse::<i64>().is_ok_and(|v| v <= 0) {
                return true;
            }
        }
        self.attr("expires")
            .and_then(|a| expires_year(&a.value))
            .is_some_and(|y| y < current_year())
    }
}

/// Every `Set-Cookie` of `msg`.
pub(crate) fn set_cookies(msg: &HttpMessage) -> Vec<SetCookie> {
    let mut out = Vec::new();
    for h in lines(msg, "set-cookie") {
        let base = h.value_span.start;
        let mut parts = Vec::new();
        let mut start = 0usize;
        for (i, b) in h.value.iter().enumerate() {
            if *b == b';' {
                parts.push((start, i));
                start = i + 1;
            }
        }
        parts.push((start, h.value.len()));
        let mut iter = parts.into_iter();
        let Some((a, b)) = iter.next() else {
            continue;
        };
        let pair = String::from_utf8_lossy(h.value.get(a..b).unwrap_or_default()).into_owned();
        let (name, value) = match pair.split_once('=') {
            Some((n, v)) => (n.trim().to_owned(), v.trim().to_owned()),
            None => (String::new(), pair.trim().to_owned()),
        };
        let attrs = iter
            .filter_map(|(a, b)| {
                let raw =
                    String::from_utf8_lossy(h.value.get(a..b).unwrap_or_default()).into_owned();
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return None;
                }
                let lead = raw.len() - raw.trim_start().len();
                let (n, v) = match trimmed.split_once('=') {
                    Some((n, v)) => (n.trim(), v.trim()),
                    None => (trimmed, ""),
                };
                Some(CookieAttr {
                    name: n.to_ascii_lowercase(),
                    value: v.to_owned(),
                    span: Span::new(base + a + lead, base + a + lead + trimmed.len()),
                })
            })
            .collect();
        out.push(SetCookie {
            line: h.line,
            name,
            value,
            attrs,
        });
    }
    out
}

/// The 4-digit year of an `Expires` date, if one is readable.
fn expires_year(value: &str) -> Option<i32> {
    value
        .split(|c: char| !c.is_ascii_digit())
        .find(|t| t.len() == 4)
        .and_then(|t| t.parse().ok())
}

/// This year (UTC), from the system clock.
pub(crate) fn current_year() -> i32 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let secs = i64::try_from(secs).unwrap_or(0);
    time::OffsetDateTime::from_unix_timestamp(secs)
        .map(|t| t.year())
        .unwrap_or(1970)
}

/// True when an `Expires` value lies in a later year than now (a coarse
/// "in the future" that needs no date parser).
pub(crate) fn expires_in_future(value: &[u8]) -> bool {
    expires_year(&String::from_utf8_lossy(value)).is_some_and(|y| y > current_year())
}

/// Cookie names that hold a session.
const SESSION_WORDS: &[&str] = &[
    "sess", "sid", "token", "auth", "jwt", "login", "remember", "connect",
];

/// True when a cookie name reads like a session cookie.
pub(crate) fn session_like(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    SESSION_WORDS.iter().any(|w| n.contains(w))
}

/// Shannon entropy of `s` in bits per byte.
pub(crate) fn entropy(s: &[u8]) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let mut counts = [0usize; 256];
    for b in s {
        counts[usize::from(*b)] += 1;
    }
    #[allow(clippy::cast_precision_loss)] // lengths far below 2^52
    let len = s.len() as f64;
    counts
        .iter()
        .filter(|c| **c > 0)
        .map(|c| {
            #[allow(clippy::cast_precision_loss)]
            let p = *c as f64 / len;
            -p * p.log2()
        })
        .sum()
}

/// True for a value that looks random (a session id, a key).
pub(crate) fn high_entropy(s: &[u8]) -> bool {
    s.len() >= 16 && entropy(s) >= 3.0
}

/// True when a cookie value is a small preference document: JSON, or
/// base64 of JSON (QA-2616: `prefs=eyJ0aGVtZSI6ImxpZ2h0In0=` is
/// `{"theme":"light"}`, random-looking only because it is encoded).
pub(crate) fn preference_value(value: &[u8]) -> bool {
    use base64::Engine as _;
    const MAX: usize = 512;
    if value.len() > MAX {
        return false;
    }
    let small_json = |b: &[u8]| {
        let t = b.trim_ascii();
        matches!(
            (t.first(), t.last()),
            (Some(b'{'), Some(b'}')) | (Some(b'['), Some(b']'))
        ) && t.iter().all(|c| (0x20..0x7f).contains(c))
    };
    if small_json(&percent_decode(value)) {
        return true;
    }
    let engines = [
        &base64::engine::general_purpose::STANDARD,
        &base64::engine::general_purpose::STANDARD_NO_PAD,
        &base64::engine::general_purpose::URL_SAFE,
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
    ];
    let v = percent_decode(value);
    engines
        .iter()
        .filter_map(|e| e.decode(&v).ok())
        .any(|d| small_json(&d))
}

/// Percent-decodes `s` (`+` read as a space); bad escapes are kept as is.
pub(crate) fn percent_decode(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'%' => {
                let hex = |b: u8| char::from(b).to_digit(16);
                match (
                    s.get(i + 1).and_then(|b| hex(*b)),
                    s.get(i + 2).and_then(|b| hex(*b)),
                ) {
                    (Some(h), Some(l)) => {
                        out.push(u8::try_from(h * 16 + l).unwrap_or(b'?'));
                        i += 3;
                    }
                    _ => {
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

/// Percent-encodes every byte that is not unreserved (RFC 3986), upper hex.
pub(crate) fn percent_encode(s: &[u8]) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = Vec::with_capacity(s.len());
    for &b in s {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b);
        } else {
            out.push(b'%');
            out.push(HEX[usize::from(b >> 4)]);
            out.push(HEX[usize::from(b & 0xf)]);
        }
    }
    out
}

/// True when `origin_host` is the request host or a subdomain of it (plan
/// §19 V5: no registrable-domain guess, so `evil.co.uk` is never the same
/// site as `shop.co.uk`, nor `attacker.github.io` as `victim.github.io`).
pub(crate) fn same_or_subdomain(origin_host: &str, host: &str) -> bool {
    let o = origin_host.trim_end_matches('.').to_ascii_lowercase();
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    o == h
        || (!h.is_empty()
            && o.ends_with(&format!(".{h}"))
            && h.parse::<std::net::IpAddr>().is_err())
}

/// The last two labels of a host (an IP stays whole). Kept for its test;
/// the CORS check uses [`same_or_subdomain`].
#[cfg(test)]
pub(crate) fn site(host: &str) -> String {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    if h.parse::<std::net::IpAddr>().is_ok() || h.starts_with('[') {
        return h;
    }
    let labels: Vec<&str> = h.split('.').collect();
    if labels.len() <= 2 {
        return h;
    }
    labels[labels.len() - 2..].join(".")
}

/// The host of an origin or URL (`https://a.b:8443/x` → `a.b`).
pub(crate) fn url_host(url: &str) -> Option<String> {
    let rest = url.trim().split_once("://").map(|(_, r)| r)?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(stripped) = host_port.strip_prefix('[') {
        stripped.split(']').next().unwrap_or_default()
    } else {
        host_port.split(':').next().unwrap_or_default()
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// The query string of a URL or request target (after `?`, before `#`).
pub(crate) fn query_of(url: &[u8]) -> Option<(&[u8], usize)> {
    let q = url.iter().position(|b| *b == b'?')?;
    let rest = url.get(q + 1..)?;
    let end = rest.iter().position(|b| *b == b'#').unwrap_or(rest.len());
    Some((rest.get(..end)?, q + 1))
}

/// One `name=value` pair of a query string, with spans relative to the
/// query's start.
#[derive(Debug, Clone)]
pub(crate) struct Pair {
    /// The raw name.
    pub name: Vec<u8>,
    /// The raw value.
    pub value: Vec<u8>,
    /// The whole pair.
    pub span: Span,
    /// The value.
    pub value_span: Span,
}

/// The pairs of a query string.
pub(crate) fn pairs(query: &[u8]) -> Vec<Pair> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for part in query.split(|b| *b == b'&' || *b == b';') {
        let len = part.len();
        let (name, value, vstart) = match part.iter().position(|b| *b == b'=') {
            Some(eq) => (&part[..eq], &part[eq + 1..], start + eq + 1),
            None => (part, &part[len..], start + len),
        };
        if !part.is_empty() {
            out.push(Pair {
                name: name.to_vec(),
                value: value.to_vec(),
                span: Span::new(start, start + len),
                value_span: Span::new(vstart, start + len),
            });
        }
        start += len + 1;
    }
    out
}

/// The request target's query pairs, spans absolute in `request`.
pub(crate) fn request_query(request: &HttpMessage) -> Vec<Pair> {
    let Some(line) = request.request_line() else {
        return Vec::new();
    };
    let Some(target) = line.target else {
        return Vec::new();
    };
    let bytes = request.span_bytes(target);
    let Some((q, off)) = query_of(bytes) else {
        return Vec::new();
    };
    let base = target.start + off;
    pairs(q)
        .into_iter()
        .map(|mut p| {
            p.span = Span::new(p.span.start + base, p.span.end + base);
            p.value_span = Span::new(p.value_span.start + base, p.value_span.end + base);
            p
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA-2616: an encoded preference document is a preference.
    #[test]
    fn an_encoded_json_value_is_a_preference() {
        assert!(preference_value(b"eyJ0aGVtZSI6ImxpZ2h0In0="));
        assert!(preference_value(b"%7B%22lang%22%3A%22en%22%7D"));
        assert!(!preference_value(b"q8Xz1LmN0pR4sT7vW2yA5bC9dE3fG6hJ"));
        assert!(!preference_value(
            b"eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2ln"
        ));
    }

    #[test]
    fn percent_decoding_is_lenient() {
        assert_eq!(percent_decode(b"api%5Fkey"), b"api_key");
        assert_eq!(percent_decode(b"a+b%2"), b"a b%2");
        assert_eq!(percent_decode(b"%"), b"%");
        assert_eq!(percent_decode(b"%zz"), b"%zz");
        assert_eq!(percent_encode(b"/a b"), b"%2Fa%20b");
    }

    #[test]
    fn site_and_url_host() {
        assert_eq!(site("app.shop.test"), "shop.test");
        assert_eq!(site("10.0.0.5"), "10.0.0.5");
        assert_eq!(url_host("https://u:p@A.B:8443/x?y").as_deref(), Some("a.b"));
        assert_eq!(url_host("null"), None);
    }

    #[test]
    fn query_pairs_carry_spans() {
        let p = pairs(b"a=1&b=&c");
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].value, b"1");
        assert_eq!(p[1].value, b"");
        assert_eq!(p[2].name, b"c");
        assert_eq!(p[2].value_span.start, p[2].value_span.end);
    }

    #[test]
    fn entropy_tells_random_from_repeated() {
        assert!(!high_entropy(b"XXXXXXXXXXXXXXXX"));
        assert!(high_entropy(b"0f3a9c27b1e84d65"));
    }
}
