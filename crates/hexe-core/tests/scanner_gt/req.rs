//! A parsed fixture request and the value extractors the fixture apps use
//! (query, form, JSON, header, cookie), plus the encoders the "encoded"
//! traps use. Everything is lenient: a fixture app never panics on a probe.

/// One request as the fixture server read it.
#[derive(Debug, Clone)]
pub struct Req {
    /// The request method as sent.
    pub method: String,
    /// The raw bytes (head and body).
    pub raw: Vec<u8>,
    /// The request target's path (no query).
    pub path: String,
    /// The raw query string (no `?`).
    pub query: String,
    /// Header `(name, value)` pairs in order.
    pub headers: Vec<(String, String)>,
    /// The body bytes.
    pub body: Vec<u8>,
}

impl Req {
    /// Parses `raw` (a full request read by the server).
    pub fn parse(raw: &[u8]) -> Self {
        let head_end = find(raw, b"\r\n\r\n").map_or(raw.len(), |p| p + 4);
        let head = String::from_utf8_lossy(&raw[..head_end]).into_owned();
        let mut lines = head.split("\r\n");
        let start = lines.next().unwrap_or_default();
        let mut parts = start.split(' ');
        let method = parts.next().unwrap_or_default().to_owned();
        let target = parts.next().unwrap_or_default();
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let headers = lines
            .filter_map(|l| {
                let (n, v) = l.split_once(':')?;
                Some((n.trim().to_owned(), v.trim().to_owned()))
            })
            .collect();
        Self {
            method,
            raw: raw.to_vec(),
            path: path.to_owned(),
            query: query.to_owned(),
            headers,
            body: raw[head_end.min(raw.len())..].to_vec(),
        }
    }

    /// A header's value (case-insensitive name).
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }

    /// Every percent-decoded value of query parameter `name`, in order.
    pub fn query_all(&self, name: &str) -> Vec<String> {
        form_values(&self.query, name)
    }

    /// Every percent-decoded value of form field `name`, in order.
    pub fn form_all(&self, name: &str) -> Vec<String> {
        form_values(&String::from_utf8_lossy(&self.body), name)
    }

    /// Every value of header `name` (case-insensitive), in order.
    pub fn header_all(&self, name: &str) -> Vec<String> {
        self.headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
            .collect()
    }

    /// The percent-decoded value of query parameter `name`.
    pub fn query(&self, name: &str) -> Option<String> {
        form_value(&self.query, name)
    }

    /// The percent-decoded value of form field `name` in the body.
    pub fn form(&self, name: &str) -> Option<String> {
        form_value(&String::from_utf8_lossy(&self.body), name)
    }

    /// The value of cookie `name` (as sent, not decoded).
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.header("cookie")?.split(';').find_map(|pair| {
            let (n, v) = pair.trim().split_once('=')?;
            (n == name).then(|| v.to_owned())
        })
    }

    /// The raw JSON text of the first member named `key` anywhere in the
    /// body (a string keeps its quotes).
    pub fn json_raw(&self, key: &str) -> Option<String> {
        json_raw(&String::from_utf8_lossy(&self.body), key)
    }

    /// The decoded value of the first member named `key` anywhere in the
    /// body: a string is unescaped and unquoted, anything else is raw.
    pub fn json(&self, key: &str) -> Option<String> {
        let raw = self.json_raw(key)?;
        Some(match raw.strip_prefix('"') {
            Some(rest) => json_unescape(rest.strip_suffix('"').unwrap_or(rest)),
            None => raw,
        })
    }
}

/// Where a fixture app reads its input from.
#[derive(Debug, Clone)]
pub enum Src {
    /// A query parameter (percent-decoded).
    Query(&'static str),
    /// A form field in the body (percent-decoded).
    Form(&'static str),
    /// A JSON member anywhere in the body (unescaped).
    Json(&'static str),
    /// A request header value.
    Header(&'static str),
    /// A cookie value (percent-decoded, as many frameworks do).
    Cookie(&'static str),
}

impl Src {
    /// The input value, if present.
    pub fn get(&self, req: &Req) -> Option<String> {
        match self {
            Self::Query(n) => req.query(n),
            Self::Form(n) => req.form(n),
            Self::Json(n) => req.json(n),
            Self::Header(n) => req.header(n),
            Self::Cookie(n) => req.cookie(n).map(|v| percent_decode(&v)),
        }
    }
}

/// The first index of `needle` in `hay`.
pub fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn form_values(s: &str, name: &str) -> Vec<String> {
    s.split('&')
        .filter_map(|pair| {
            let (n, v) = pair.split_once('=').unwrap_or((pair, ""));
            (n == name).then(|| percent_decode(v))
        })
        .collect()
}

fn form_value(s: &str, name: &str) -> Option<String> {
    s.split('&').find_map(|pair| {
        let (n, v) = pair.split_once('=').unwrap_or((pair, ""));
        (n == name).then(|| percent_decode(v))
    })
}

/// Percent-decodes `s` (`+` is a space).
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(b) => {
                        out.push(b);
                        i += 3;
                    }
                    Err(_) => {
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
    String::from_utf8_lossy(&out).into_owned()
}

/// Entity-encodes everything but ASCII alphanumerics (a correct HTML sink).
pub fn html_encode(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_string()
            } else {
                format!("&#{};", c as u32)
            }
        })
        .collect()
}

fn json_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// The raw text of the first `"key": value` member in `body`.
fn json_raw(body: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let start = body.find(&pat)? + pat.len();
    let rest = body[start..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let bytes = rest.as_bytes();
    let first = *bytes.first()?;
    let end = match first {
        b'"' => {
            let mut i = 1;
            let mut esc = false;
            loop {
                let b = *bytes.get(i)?;
                if esc {
                    esc = false;
                } else if b == b'\\' {
                    esc = true;
                } else if b == b'"' {
                    break i + 1;
                }
                i += 1;
            }
        }
        b'[' | b'{' => {
            let (open, close) = if first == b'[' {
                (b'[', b']')
            } else {
                (b'{', b'}')
            };
            let mut depth = 0usize;
            let mut in_str = false;
            let mut esc = false;
            let mut i = 0;
            loop {
                let b = *bytes.get(i)?;
                if in_str {
                    if esc {
                        esc = false;
                    } else if b == b'\\' {
                        esc = true;
                    } else if b == b'"' {
                        in_str = false;
                    }
                } else if b == b'"' {
                    in_str = true;
                } else if b == open {
                    depth += 1;
                } else if b == close {
                    depth -= 1;
                    if depth == 0 {
                        break i + 1;
                    }
                }
                i += 1;
            }
        }
        _ => bytes
            .iter()
            .position(|b| matches!(b, b',' | b'}' | b']') || b.is_ascii_whitespace())
            .unwrap_or(bytes.len()),
    };
    Some(rest[..end].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extractors_read_every_source() {
        let raw = b"POST /a/1/x?q=a%3Cb&r=1 HTTP/1.1\r\nHost: h\r\nCookie: s=abc; t=x%22y\r\n\
            X-Note: hi\r\n\r\n{\"a\":{\"b\":{\"q\":\"v\\\"w\"}},\"n\":[{\"qty\": 2}],\"age\": 30}";
        let req = Req::parse(raw);
        assert_eq!(req.query("q").as_deref(), Some("a<b"));
        assert_eq!(req.cookie("s").as_deref(), Some("abc"));
        assert_eq!(Src::Cookie("t").get(&req).as_deref(), Some("x\"y"));
        assert_eq!(req.header("x-note").as_deref(), Some("hi"));
        assert_eq!(req.json("q").as_deref(), Some("v\"w"));
        assert_eq!(req.json_raw("qty").as_deref(), Some("2"));
        assert_eq!(req.json_raw("age").as_deref(), Some("30"));
        assert_eq!(req.path, "/a/1/x");
        assert_eq!(percent_decode("%"), "%");
        assert_eq!(percent_decode("a%2"), "a%2");
    }
}
