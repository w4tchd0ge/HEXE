//! The strict reading of a request's head Replay-as insists on.
//!
//! Servers disagree about lines HTTP does not allow: one skips ` Host: x`,
//! the next obeys it. An identity's credentials must not depend on that, so
//! a head that is not plain HTTP is refused with the line that is wrong;
//! the user can clean it in Recast. What browsers and HTTP/2 captures give
//! (HEXE writes `:authority` as `Host`) always passes.

use super::engine::ReplayError;
use crate::http::HttpMessage;
use crate::net::{parse_authority, Scheme, Target};

/// True for a character of an HTTP token (RFC 9110 §5.6.2).
pub(super) fn is_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(token_byte)
}

fn token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

fn at(line: usize, what: &str) -> ReplayError {
    ReplayError::Malformed(format!("line {line} {what}"))
}

/// Checks every line of the head: a request line, then `name: value` lines,
/// then an empty one, all ended the same way.
pub(super) fn lines(request: &HttpMessage) -> Result<(), ReplayError> {
    let mut crlf = None;
    let mut rest = request.as_bytes();
    let mut n = 0;
    loop {
        n += 1;
        let Some(end) = rest.iter().position(|b| *b == b'\n') else {
            return Err(at(n, "is the last one, without an empty line after it"));
        };
        let (line, after) = rest.split_at(end);
        rest = after.get(1..).unwrap_or_default();
        let (line, cr) = match line.strip_suffix(b"\r") {
            Some(l) => (l, true),
            None => (line, false),
        };
        if *crlf.get_or_insert(cr) != cr {
            return Err(at(n, "ends unlike the lines before it"));
        }
        if line
            .iter()
            .any(|b| (*b < 0x20 && *b != b'\t') || *b == 0x7f)
        {
            return Err(at(n, "holds a control character"));
        }
        if n == 1 {
            let parts: Vec<&[u8]> = line.split(|b| *b == b' ').collect();
            let [method, target, version] = parts.as_slice() else {
                return Err(at(n, "is not `METHOD target version`"));
            };
            let ok = !method.is_empty()
                && method.iter().all(|b| token_byte(*b))
                && !target.is_empty()
                && !target.contains(&b'\t')
                && version.starts_with(b"HTTP/");
            if !ok {
                return Err(at(n, "is not `METHOD target version`"));
            }
            continue;
        }
        match line {
            [] => return Ok(()),
            [b' ' | b'\t', ..] => return Err(at(n, "starts with a space")),
            [b':', ..] => return Err(at(n, "starts with a colon")),
            _ => {}
        }
        let Some(colon) = line.iter().position(|b| *b == b':') else {
            return Err(at(n, "has no colon"));
        };
        let name = line.get(..colon).unwrap_or_default();
        if !name.iter().all(|b| token_byte(*b)) {
            return Err(at(n, "has a header name HTTP does not allow"));
        }
    }
}

/// A host and port as they compare: `shop.test.` is `shop.test`.
pub(super) fn host_key(text: &str, target: &Target) -> Option<(String, u16)> {
    if text.contains(|c: char| c.is_whitespace() || c.is_control() || "/@,?#\\".contains(c)) {
        return None;
    }
    let (host, port) = parse_authority(text.as_bytes(), target.scheme.default_port())?;
    let host = host.to_ascii_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    (!host.is_empty()).then(|| (host.to_owned(), port))
}

/// The authority of an absolute request target. A target is `/path`, `*` for
/// OPTIONS, or an `http(s)://` URL of the connection's scheme; servers and
/// proxies read anything else (`@other/x`, `http:other/x`, `other/x`) in
/// ways that lead to another host.
fn target_authority(request: &HttpMessage, to: &Target) -> Result<Option<String>, ReplayError> {
    let wrong = |what: &str| Err(ReplayError::Malformed(format!("line 1: its target {what}")));
    let bytes = request.as_bytes();
    let line = bytes.split(|b| *b == b'\r' || *b == b'\n').next();
    let mut words = line.unwrap_or_default().split(|b| *b == b' ');
    let (method, target) = (words.next(), words.next().unwrap_or_default());
    if target.starts_with(b"/") || (target == b"*" && method == Some(b"OPTIONS")) {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(target);
    let Some((scheme, rest)) = text.split_once("://") else {
        return wrong("is neither a /path nor an http(s):// URL");
    };
    match Scheme::from_bytes(scheme.as_bytes()) {
        None => return wrong("is neither a /path nor an http(s):// URL"),
        Some(s) if s != to.scheme => return wrong("has another scheme than the connection"),
        Some(_) => {}
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('\\') {
        return wrong("has a backslash before the path");
    }
    if authority.contains('@') {
        return wrong("has a user before the host");
    }
    Ok(Some(authority.to_owned()))
}

/// The host `request` is for, as written: its one `Host`, with which an
/// absolute URL has to agree.
pub(super) fn host(request: &HttpMessage, target: &Target) -> Result<String, ReplayError> {
    let wrong = |what: String| Err(ReplayError::Malformed(what));
    let mut hosts = request.headers_named("host");
    let (Some(h), None) = (hosts.next(), hosts.next()) else {
        let n = request.headers_named("host").count();
        return wrong(format!("it needs one Host header and has {n}"));
    };
    let host = request.span_text(h.value).into_owned();
    let Some(key) = host_key(&host, target) else {
        return wrong("its Host is not host[:port]".to_owned());
    };
    if let Some(authority) = target_authority(request, target)? {
        if host_key(&authority, target) != Some(key) {
            return wrong("its URL and its Host name different hosts".to_owned());
        }
    }
    Ok(host)
}
